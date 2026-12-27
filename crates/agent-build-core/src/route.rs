//! Which invocations build in the slot. Only those that build do; everything else runs as is, as
//! if agb were not there, so an agent can put `agb` in front of any xcodebuild or cargo command.
use crate::args::{Invocation, USAGE, actions, parse};

/// The build tool the caller named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Xcodebuild,
    Cargo,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::Xcodebuild => "xcodebuild",
            Tool::Cargo => "cargo",
        }
    }
}

/// A build that runs in the slot, with its parsed arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotBuild {
    Xcodebuild(Invocation),
    Cargo(crate::cargo::Invocation),
}

impl SlotBuild {
    pub fn tool(&self) -> Tool {
        match self {
            SlotBuild::Xcodebuild(_) => Tool::Xcodebuild,
            SlotBuild::Cargo(_) => Tool::Cargo,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Slot(SlotBuild),
    /// Does not build in the slot: the tool runs with these arguments, untouched, in the caller's
    /// directory, exactly as without agb.
    AsIs(Tool, Vec<String>),
}

/// `argv` is everything after the program name; the error is the message to print.
pub fn request(argv: &[String]) -> Result<Request, String> {
    let (first, rest) = argv.split_first().ok_or_else(|| USAGE.to_string())?;
    match first.as_str() {
        "cargo" => Ok(match crate::cargo::parse(rest).map_err(|e| e.message())? {
            Some(inv) => Request::Slot(SlotBuild::Cargo(inv)),
            None => Request::AsIs(Tool::Cargo, rest.to_vec()),
        }),
        "xcodebuild" if !in_slot(rest) => Ok(Request::AsIs(Tool::Xcodebuild, rest.to_vec())),
        _ => parse(argv).map(|inv| Request::Slot(SlotBuild::Xcodebuild(inv))).map_err(|e| e.message()),
    }
}

/// Flags without which xcodebuild refuses `-derivedDataPath` ("The flag -scheme, -testProductsPath,
/// or -xctestrun is required when specifying -derivedDataPath", Xcode 27.2), so the slot cannot
/// hold the build. Without them (`-list`, a `-target` build) xcodebuild runs as is.
const SLOT_NEEDS: [&str; 3] = ["-scheme", "-testProductsPath", "-xctestrun"];
/// Modes in which xcodebuild does not build what the slot keeps: it prints information, resolves
/// packages, exports or packages what was built, or manages Xcode itself.
const NOT_BUILDING: [&str; 19] = [
    "-list",
    "-showBuildSettings",
    "-showdestinations",
    "-showsdks",
    "-showTestPlans",
    "-showComponent",
    "-version",
    "-help",
    "-usage",
    "-license",
    "-resolvePackageDependencies",
    "-exportArchive",
    "-exportNotarizedApp",
    "-create-xcframework",
    "-exportLocalizations",
    "-importLocalizations",
    "-checkFirstLaunchStatus",
    "-runFirstLaunch",
    "-downloadPlatform",
];

/// Whether these xcodebuild arguments build in the slot: they name a scheme (or test products),
/// are not one of the modes that build nothing, and are more than a lone `clean`, which would
/// otherwise empty the build every worktree of the project shares.
pub fn in_slot(args: &[String]) -> bool {
    let has = |list: &[&str]| args.iter().any(|a| list.contains(&a.as_str()));
    let named = actions(args);
    let only_clean = !named.is_empty() && named.iter().all(|a| *a == "clean");
    has(&SLOT_NEEDS) && !has(&NOT_BUILDING) && !only_clean
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    // A1.1
    #[test]
    fn rejects_anything_but_xcodebuild_and_cargo() {
        assert_eq!(request(&[]), Err(USAGE.to_string()));
        assert!(request(&v(&["swift", "build"])).is_err_and(|m| m.contains("only xcodebuild and cargo")));
        assert!(request(&v(&["xcrun", "xcodebuild", "build", "-scheme", "App"])).is_err_and(|m| m.contains("agb xcodebuild")));
    }

    // A34
    #[test]
    fn invocations_that_build_run_in_the_slot() {
        for args in [
            &["build", "-scheme", "App"][..],
            &["-workspace", "App.xcworkspace", "-scheme", "App", "-destination", "generic/platform=iOS Simulator"],
            &["test", "-scheme", "Modules-Package", "-only-testing:IMTests"],
            &["-quiet", "archive", "-scheme", "App", "-archivePath", "a.xcarchive"],
            &["build-for-testing", "-scheme", "App"],
            &["test-without-building", "-xctestrun", "o/App.xctestrun"],
            &["test-without-building", "-testProductsPath", "o/App.xctestproducts"],
            &["analyze", "-scheme", "App"],
            &["clean", "build", "-scheme", "App"],
            &["-scheme", "clean", "build"],
        ] {
            let mut argv = v(&["xcodebuild"]);
            argv.extend(v(args));
            assert!(matches!(request(&argv), Ok(Request::Slot(SlotBuild::Xcodebuild(_)))), "{args:?}");
        }
        assert!(matches!(request(&v(&["cargo", "test", "-p", "x"])), Ok(Request::Slot(SlotBuild::Cargo(_)))));
    }

    // A31
    #[test]
    fn invocations_that_do_not_build_run_as_is_with_their_arguments_untouched() {
        for args in [
            &[][..],
            &["-list"],
            &["-list", "-workspace", "App.xcworkspace"],
            &["-version"],
            &["-showsdks"],
            &["-showBuildSettings", "-scheme", "App"],
            &["-showdestinations", "-scheme", "App"],
            &["-resolvePackageDependencies", "-workspace", "W.xcworkspace", "-scheme", "App"],
            &["-exportArchive", "-archivePath", "a.xcarchive", "-exportOptionsPlist", "o.plist", "-exportPath", "out"],
            &["-create-xcframework", "-library", "x.a", "-output", "X.xcframework"],
            &["build", "-target", "App"],
            &["clean", "-scheme", "App"],
        ] {
            let mut argv = v(&["xcodebuild"]);
            argv.extend(v(args));
            assert_eq!(request(&argv), Ok(Request::AsIs(Tool::Xcodebuild, v(args))), "{args:?}");
        }
        assert_eq!(request(&v(&["cargo", "fmt", "--check"])), Ok(Request::AsIs(Tool::Cargo, v(&["fmt", "--check"]))));
    }
}
