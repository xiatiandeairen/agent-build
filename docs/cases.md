# 用例

每行守一个对外行为。外层 A1、A2 是用户能观察到的验收；内层 A1.1 等是支撑它的细节，放在能抓住问题的最便宜那一层。守它的测试在 `#[test]` 上方的注释里写编号（如 `// A3, A3.1`），搜编号就能找到；tests/ 里不守用例的测试写 `// outside the table: <原因>`。`scripts/check-cases.py` 核对两边对得上。

- 验证：单元（core 纯逻辑，不碰 git 和 Xcode，毫秒级）、集成（临时 git 仓库 + 假 xcodebuild，秒级）、冒烟（真 xcodebuild 编样例工程，`just smoke`，交付前必跑）、实测（my-app 上人工跑并记录，Xcode 升级后重跑）。
- 测试注入：集成测试用环境变量 `AGENT_BUILD_XCODEBUILD` 指向 `tests/fixtures/fake-xcodebuild`，它按 `FAKE_*` 变量输出录制的日志、按指定退出码结束、挂起或改写文件；HOME 和 XDG 目录指向临时目录。
- 状态：待实现的只计数；标为已实现的必须有标了编号的测试。全部为已实现时完成。

## 外层验收

| 编号 | 情形 → 预期 | 防什么错 | 验证 | 状态 |
| --- | --- | --- | --- | --- |
| A1 | 样例工程不写任何配置，运行 `agent-build xcodebuild build -scheme App -destination 'generic/platform=iOS Simulator'` → 退出码 0，末尾有汇总行，给出的产物目录里有 .app；再跑 `test` → 给出的结果包路径存在；再加一处编译错误 → 退出码 65，错误按 `worktree 路径:行:列: error:` 输出（真 xcresulttool） | 参数拼错、槽的 DerivedData 没生效、产物路径算错：只有真 xcodebuild 能暴露 | 冒烟 | 已实现 |
| A2 | 同一 worktree 不改再编 → 槽里 0 个文件的修改时间变化；改 1 个文件 → 只有它变；同项目新 worktree → 用同一个槽，只有两者差异的文件变 | 同步碰到没变的文件，Xcode 大面积重编（结果仍正确，最难发现） | 集成 | 已实现 |
| A3 | 同步后，槽里被跟踪和未忽略的文件与 worktree 逐字节相同，worktree 没有的槽里也没有，被忽略的不复制。逐一覆盖：切提交、修改、新增未跟踪、删除、暂存后删除、重命名、文件名含空格和中文、符号链接、可执行位变化、子模块换提交、嵌套子模块、上一轮复制进来的未提交文件这一轮已撤销 | 唯一属于我们的正确性 bug：编出来的东西和 worktree 不一致 | 集成 | 已实现 |
| A4 | 编译前后调用方 worktree 里 `.agents/agent-build/output/` 以外的文件、index、HEAD、git 配置不变，`git status --porcelain --untracked-files=all` 前后相同；origin 指向不可达地址时照常完成；调用方没初始化的子模块在槽里也没有 | 改到用户仓库、偷偷联网、替工程初始化：这些错不会让编译失败 | 集成 | 已实现 |
| A5 | 同项目两个调用同时开始 → 后者打印"在等 <worktree>"，前者结束后才开始，两个都成功；不同项目不互相等；持有者收到 SIGTERM → xcodebuild 先停、再释放锁；持有者被 kill -9 → 后来者等残留的 xcodebuild 结束后再接管（锁是 flock，文件描述符交给 agent-build 启动的每个进程继承，内核在最后一个持有进程退出时释放，不需要判断失效锁） | 两个编译同时写一个槽，结果被破坏且难以复现 | 集成 | 已实现 |
| A6 | 假 xcodebuild 打印报错并以 65 退出 → 报错原样输出（路径已改写），退出码 65，只调用一次；同步失败、重建槽再同步一次仍失败（worktree 里有读不了的文件）→ 先输出一行说明重建，再以退出码 125 结束，不调用 xcodebuild；完整日志在 worktree 的 `.agents/agent-build/output/build.log`，汇总行的 `log=` 指向它 | 掩盖失败、偷偷重试、退出码让 CI 误判 | 集成 | 已实现 |
| A7 | 假 xcodebuild 配合用真 Xcode 录制的结果包 JSON（`tests/fixtures/xcresult`，由假 xcresulttool 提供）→ 编译期间终端只有一行起始提示，原始输出只进日志；编完依次输出错误（`路径:行:列: error: …`，路径已改写）、失败的测试、阶段耗时、P4、未命中最多的 target、P5、结果包和产物路径、汇总行（含 errors、warnings）；失败但读不到结果包时，输出原始输出的最后 30 行；下次同步把被改写的文件改回 | G6 的输出整体对不上：缺行、顺序乱、刷屏；失败时看不到原因 | 集成 | 已实现 |
| A8 | 没有配置文件 → 每个项目的缓存上限 20G，缓存目录是这个项目槽里的 `CompilationCache/`，DerivedData 是槽里 `DerivedData/` 下这次所编容器的那一份；写 `cache_limit: 10G` → 传给 xcodebuild 的是 10G；配置写错 → 退出码 64，指出行号 | 配置没生效或写错时被悄悄忽略 | 集成 | 已实现 |
| A9 | `just check` 一条命令跑完格式、clippy（禁止 unwrap/expect/panic，函数 ≤ 60 行）、全部单元和集成、单文件 ≤ 400 行、无第三方依赖、用例表核对 | 代码质量约束悄悄退化 | 实测 | 已实现 |
| A11 | 工程依赖被 git 忽略的文件（P8）：没声明时编译失败、错误里带着这个文件的路径 → 输出可直接追加进声明文件的 `ignored_inputs:` 片段，列出这个文件，不出现前提编号（错误里只有符号名、没有路径时无从点名），被跟踪的文件报错不点名；在 `.agents/agent-build/config.yaml` 声明后 → 文件、目录、可执行位、符号链接原样进槽，只重写变化的文件（按内容比较），内容变了但大小不变、编译改写了槽里的文件、只改了可执行位，下次都跟上 worktree，worktree 里删掉的槽里也删；从声明里去掉 → 槽里删掉；声明写错 → 退出码 64 带行号，不编译 | 编出来的东西用了过时的被忽略文件；失败时报错指向 worktree 里明明存在的文件，让人找错方向 | 集成 | 已实现 |
| A12 | 样例 SampleWorkspace 放在仓库的 `ios/` 子目录（`-workspace`，App 依赖一个本地 SwiftPM 包，包里有 Swift 和 ObjC 两个 target，ObjC 公开头被 Swift 引用），整个仓库放在路径含空格和中文的目录下；在 `ios/` 里 `agb xcodebuild build -workspace SampleWorkspace.xcworkspace -scheme App -destination 'generic/platform=iOS Simulator'` → 退出码 0，产物目录在仓库根的 `.agents/agent-build/output/Products`，里面有 App.app；不改再编（output 已在 worktree 里）→ `miss=0`；ObjC 公开头加一个方法声明再编 → 退出码 0；造一个编译错误 → 错误行指向 worktree 里含空格和中文的路径；`agb xcodebuild -resolvePackageDependencies -workspace SampleWorkspace.xcworkspace -scheme App` → 退出码 0，没有 `products=` 行 | 真 xcodebuild 只跑过 `-project` 纯 Swift；公开样本里 workspace 50%、子目录 34%、ObjC 混编 39%、本地包 28%；worktree 里的 `.agents/agent-build/` 被 Xcode 或 SwiftPM 当成输入，每次都重编 | 冒烟 | 已实现 |
| A13 | 在 SampleWorkspace 的包目录里 `agb xcodebuild test -scheme <包>-Package -destination 'id=<iOS 模拟器>' -only-testing:<一个改成失败的测试>` → 退出码 65，输出 `agb: test failed: <该测试>`；改回后退出码 0；回 `ios/` 不改代码再编 App → `hit=0 miss=0`（workspace 和包各有自己的 DerivedData，换容器不重做任何任务，D11） | 在包目录里只给 `-scheme` 的 CI 占 18%；workspace 和包两种容器轮流用同一个 DerivedData 时互相作废，每次换边都重做（acme-ios 交替编 AcmeApp 与 Modules-Package，每次约 1200 个任务、多 45～50 秒），G1 悄悄失效 | 冒烟 | 已实现 |
| A14 | SampleApp，同一仓库的两个 worktree A、B：A 让一个测试失败后 `agb xcodebuild build-for-testing -project SampleApp.xcodeproj -scheme CoreTests -destination platform=macOS` → 产物目录（A 的 `.agents/agent-build/output/Products`）里有 `.xctestrun`；B 不改代码同样 build-for-testing；A `agb xcodebuild test-without-building -xctestrun <A 的那份> -destination platform=macOS` → 退出码 65，输出 `agb: test failed: …` 点名 A 改坏的那个测试；B 用自己那份 → 退出码 0；A 再按 scheme 跑 `agb xcodebuild test-without-building -project SampleApp.xcodeproj -scheme CoreTests -destination platform=macOS` → 退出码 64，一行 `agb: refused:` 点名 A 的那份 `.xctestrun`，不调用 xcodebuild；A 重新 build-for-testing 后同一条 → 退出码 65，点名同一个测试 | 14% / 11% 的 CI 用两段式；两段之间同项目另一个 worktree 编过，测到的就是别人的二进制，结论错了还看不出来：按 scheme 跑时 xcodebuild 直接从槽里共用的 DerivedData 取测试包，退出码 0 跑的是别人的测试 | 冒烟 | 已实现 |
| A15 | 4 个公开 app 声明好被忽略的输入后（声明只在本地，不提交上游）：Swiftfin 模拟器 build；NetNewsWire 声明构建阶段生成的 `SecretKey.swift`、跑 macOS 测试计划；Bark 先 `pod install`、声明 `Pods/`、用 workspace build；GitUp（子模块）在 `GitUpKit` 子目录跑 macOS 测试 → 每个退出码 0；编完槽里 `git status` 干净，或 P5 行点名被改写的文件；不声明直接编 Bark → 失败并点名 `Pods/` 下缺的文件（错误里带路径）；记录每个 app 的 sync 耗时和读结果包耗时 | 远程 SwiftPM + 宏、CocoaPods、构建阶段生成的文件、子模块 + 纯 ObjC + macOS，样例工程证明不了；P8 点名在真实报错里能否找对文件；大工程上同步和读结果包的耗时 | 实测 | 待实现 |
| A16 | 用临时 XDG 目录写 `cache_limit: 2G`，在 Swiftfin 上冷编一次 → 编完缓存超过 2G 时，输出 `cache … exceeded cache_limit 2G and was cleared`，这个项目的缓存目录被删掉；再编一次 → 退出码 0 | Xcode 27.2 不执行 `COMPILATION_CACHE_LIMIT_SIZE`（实测设 2G 长到 3.1G）；agb 不清理时磁盘只增不减，后果难撤回 | 实测 | 待实现 |
| A17 | SampleApp：`agb xcodebuild archive -project SampleApp.xcodeproj -scheme App -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO` → 退出码 0，输出的 `archive=` 路径是 worktree 的 `.agents/agent-build/output/App.xcarchive`，里面有 `Products/Applications/App.app` | 21% 的 CI 直接 archive；注入的 `-archivePath` 和 archive 路径只在单元层测过 | 冒烟 | 已实现 |
| A18 | 调用方是 `--depth 1` 浅克隆 → 建槽成功，同步后逐字节相同；调用方再 `git fetch --depth 1` 到更新的提交 → 再次同步成功；删掉调用方，同一 origin 的新浅克隆（更新的提交）→ 用同一个槽同步成功，退出码 0 | 67% 的 CI 检出是浅克隆；槽从调用方本地 fetch，浅仓库之间互相 fetch 可能缺对象或被拒；出错时持久 runner 上每次 CI 都以 125 失败，G4 落空 | 集成 | 已实现 |
| A19 | 同一项目的两个 worktree A、B（假 xcodebuild 把是谁编的写进产物和日志）：A 编完 → 产物、结果包、日志都在 A 的 `.agents/agent-build/output/`，输出行指向那里；B 再编 → 只有一个槽，A 的 output 里每个文件的内容和修改时间都不变；A 再编但失败 → A 的 output 里只有这次的结果包和日志，没有上次的产物；全程 B 的 output 不变 | 调用方装、测、导出用的是别的 worktree 的产物；output 里新旧两次的东西混在一起 | 集成 | 已实现 |
| A20 | 编完后在 worktree 里 `git add -A` → 暂存的只有项目自己的 `.agents/agent-build/config.yaml` 和别的工具放在 `.agents/` 下的文件（如 `.agents/skills/`，内容不变），output 下的文件一个都没有；`output/.gitignore` 第一行写明由 agent-build 创建；下一次同步后槽的 `source/` 里有 config.yaml，没有 `.agents/agent-build/output` | 产物被误提交；上一次的产物被当成源码；agb 动了 `.agents/` 里别的工具的文件改动同步进槽，每次多拷一份 | 集成 | 已实现 |
| A21 | 样例 CargoSample（两个 crate、构建脚本、静态库、程序，零依赖）：`agb cargo build` → 退出码 0，产物在 worktree 的 `.agents/agent-build/output/target/debug/`，worktree 里没有 `target/`；不改再编 → `units fresh=4 rebuilt=0`；`agb cargo run --bin sample-tool` → 程序输出原样显示；测试失败 → 退出码 101，输出 `agb: test failed: 名字: worktree 路径:行:列: 原因`；编译错误 → 101，错误按 `worktree 路径:行:列: error: 信息` 输出，rustc 的完整文字在 build.log | 参数拼错、target 没固定在槽里、路径没改写回 worktree、程序输出被吞 | 集成 | 已实现 |
| A22 | 两个 worktree：X 在新提交（版本 v2），Y 在旧提交（v1）且源码修改时间早于任何一次编译；按 X、Y、X、Y 轮流 `agb cargo run` → 每次输出自己提交的版本 | Cargo 只看修改时间：共用 target 时旧 worktree 静默拿到别人的产物（实测 h2：1.3 秒、重编 0 个） | 集成 | 已实现 |
| A23 | X 编过后，同一提交的 worktree Y 编 → `rebuilt=0`；Y 只改了 sample-ffi 的程序 → `agb: rebuilt: sample-ffi` | 同步碰了没变的文件，换 worktree 就全量重编（结果仍正确，最难发现） | 集成 | 已实现 |
| A24 | 环境里 `RUSTC_WRAPPER` 指向一个一运行就失败的脚本 → 编译照常成功，输出 `agb: RUSTC_WRAPPER cleared` | kache 一类 wrapper 混进槽，带进它缓存 key 的漏洞（C 编译器前的缓存是前提 R3，不由 agb 处理） | 集成 | 已实现 |
| A25 | 带 `--target-dir`、环境变量 `CARGO_TARGET_DIR`、指向 worktree 的 `--manifest-path` → 前者丢掉并提示、目录不被创建，后者改指向槽并提示 | 编的是 worktree 而不是槽，同步白做 | 集成 | 已实现 |
| A26 | build 后 output 的 `target/` 里只有 `debug/libsample_ffi.a` 和 `debug/sample-tool`；之后 `check`、`test` 不动它；编译失败 → 没有 `target/`，也不输出 `products=` | 拷了 GB 级中间产物；把旧产物当成这次的 | 集成 | 已实现 |
| A27 | 同一仓库：假 xcodebuild 编译进行中时 `agb cargo build` → 输出在等它、它结束后才编；两者都成功，output 里 `Products/` 和 `target/` 并存 | 两个工具同时写一个槽，或互相删掉对方的产物 | 集成 | 已实现 |
| A28 | rust-sdk 实测：两个 worktree 日常编译、A→B→A、一个 worktree 改代码后另一个切回、出包脚本那条 4 目标平台的 cargo build 改走 agb；记录耗时；切回后的 `libcore_ffi.a` 与冷编逐字节一致。2026-11-21 实测（44b1806，全新槽，load average 约 18）：dev 冷编 29.1 秒；不改再编 0.7 秒；同提交的另一个 worktree 0.7 秒、`rebuilt=0`；换到 Cargo.lock 不同的旧提交 B 20.2 秒、重编 17 个；切回 A 6.7 秒、重编 13 个，哈希与冷编相同；A2 加一个导出函数后编 3.5 秒、重编 1 个、产物里有该符号，A 再编 3.2 秒、哈希与冷编相同且没有该符号；出包 4 个目标平台冷编 218.7 秒，同提交另一个 worktree 1.1 秒、`rebuilt=0`、4 个 `.a` 哈希都相同（这组用 44b1806，当时 agb 还设 `KACHE_DISABLED=1`，之后按 R3 去掉）。同时编译（d29093e，热槽）：A 与 A2、A2 改代码与 A、A/A2/B 三个、A 出包与 A2 日常编译四组同时发起，持槽区间互不重叠，后到的输出在等谁，各自产物哈希正确（A2 的改动只出现在 A2 的产物里）；B 用过槽后 A 出包重编 52 个单元（13 个工作区包 × 4 个目标平台，122.7 秒），是槽内容来回切换的代价。未做：出包脚本其余步骤（UniFFI 生成、strip、xcframework）改读 `output/target/`，属接入方 | 样例工程证明不了真实项目上的收益和正确性 | 实测 | 已实现 |
| A29 | 依赖动态 SwiftPM 包的 iOS App：worktree A 编完，worktree B（包里返回不同的值）编进同一个槽，再把 A 的 output 里的 `.app` 装到模拟器启动 → 加载的是 A 的动态库；再用 `agb xcodebuild test-without-building` 跑 A 的依赖该包的测试 → 测的是 A 的动态库。2026-12-07 原型工程实测：装包时 A、B 各打印自己的版本，rpath 指向 `<槽>/out/<哈希>`；槽里是 B 的库时，A 的测试通过（只认 A 的版本），改动前的 agb 也通过，因为 `.xctestrun` 的 `DYLD_FRAMEWORK_PATH` 先于 rpath 指向 output；改写后的 `.xctest` 签名校验通过 | 装到模拟器的包按 rpath 加载槽里别的 worktree 刚编的库（D10） | 实测 | 已实现 |
| A30 | 同项目 worktree A 编完，槽里留下 A 的编译生成、没声明的被忽略文件（生成代码、`venv/`、被忽略目录里声明路径旁边的文件、子模块里的 `build/` 和 `.xcframework`）→ A 不改再编，它们都还在；换 worktree B 编 → 它们都不在槽里，槽里被跟踪和未忽略的文件与 B 相同；B 声明的输入（文件、被忽略目录里的路径、子模块里的路径）内容是 B 的，内容和修改时间都没变的不被删也不被重写（ctime 不变）；B 有同名的被忽略文件但没声明、编译报错带着它的路径 → P8 点名它 | 上一个 worktree 编出来的被忽略文件留在槽里，下一个 worktree 悄悄用上（acme-ios 旧 Rust 绑定报 15 个 `Cannot find type`）；清的时候把几 GB 的声明输入删了再整份拷回 | 集成 | 已实现 |
| A31 | xcodebuild 不编译的调用（`-list`、`-version`、`-showsdks`、`-showBuildSettings -scheme App`、`-showdestinations -scheme App`、`-resolvePackageDependencies -scheme App`、`-exportArchive -archivePath a.xcarchive …`、`-create-xcframework …`、不带 `-scheme` 的 `build -target App`、只有 `clean` 的 `clean -scheme App`）→ stderr 先一行 `agb: not a slot build; running as is: …`，然后假 xcodebuild 收到的参数与输入逐个相同（`-archivePath` 等不丢、不注入），工作目录是调用目录（含子目录），其余输出逐字节是它的，退出码是它的；新项目不建槽，已有槽的文件修改时间不变；worktree 的 output 不动；另一个 agb 占着槽时不等 | 不编译的调用被注入它不认的参数（`-list` 因 `-derivedDataPath` 失败）；`-exportArchive` 的 `-archivePath` 被丢；查一下信息就等锁、删上次的产物 | 集成 | 已实现 |
| A32 | cargo 不在槽里编的调用（`fmt`、`fmt --check`、`add`、`update`、`clippy --fix`、`metadata`、`install --path .`、`clean`、不认识的子命令如 `ndk build`、没有子命令的 `--version`）→ 同 A31：一行提示、参数、工作目录、退出码、输出都是 cargo 的；`RUSTC_WRAPPER`、`CARGO_TARGET_DIR` 照样生效、`--target-dir` 不丢；`fmt` 改的是 worktree 里的文件；`clean` 不动槽的 target 目录，之后在槽里再编不重编 | fmt、add 被拒，agent 只能去掉 agb 重试，或改到槽里被下次同步冲掉；clean 把所有 worktree 共用的槽清冷 | 集成 | 已实现 |
| A33 | 直通的进程行为：工具打印的 pid 就是 agb 的 pid（exec，不另起子进程），stdin 原样交给它；工具不存在 → 退出码 127 并说明；不在 git 仓库里直通照常执行，进槽的调用仍按 A1.4 退出 64 | 包一层子进程后信号、stdin、退出状态和直接调用不一样；直通也要求 git 仓库 | 集成 | 已实现 |
| A34 | 会编译的调用都进槽：xcodebuild 带 `-scheme`、`-xctestrun` 或 `-testProductsPath` 的 `build`、`test`、`archive`、`build-for-testing`、`test-without-building`、`analyze`、`clean build`、不写动作的（默认 build）；cargo 的 `build`、`b`、`rustc`、`check`、`c`、`clippy`（不带 `--fix`）、`doc`、`d`、`test`、`t`、`bench`、`run`、`r`，含 `+工具链`、子命令前的选项和 `--` 之后的参数 → 走槽里的完整流程，没有直通提示；其中按 scheme 的 `test-without-building`（不带 `-xctestrun`、`-testProductsPath`）只在槽里的测试产物是这个 worktree 编的时候才跑，否则拒绝（A14.1） | 该进槽的被判成直通，在 worktree 里悄悄冷编，槽没用上 | 单元；集成 | 已实现 |
| A35 | 真实项目实测：acme-ios 的 `agb xcodebuild -list -workspace AcmeApp.xcworkspace`、`-version` 与直接调用的输出（去掉提示行）相同；`-workspace AcmeApp.xcworkspace -scheme AcmeApp … build` 进槽、`~/Library/Developer/Xcode/DerivedData/` 不新增 `AcmeApp-*`；archive 后 `agb xcodebuild -exportArchive -archivePath <output>/AcmeApp.xcarchive …` 与直接调用结果相同；im-core 的 `agb cargo fmt --check`、`agb cargo fmt` 与直接调用的退出码和 `git diff` 相同，`agb cargo clean` 后 `agb cargo build` 为 `rebuilt=0`，`agb cargo metadata --format-version 1` 的 stdout 是合法 JSON | 样例工程证明不了真实项目的调用都分得对 | 实测 | 待实现 |
| A10 | 价值验证：在公开 app 上按下方"价值验证"表跑 V1–V7（同机、交替跑基准和 agb、各 3 次取中位数、开跑前负载低于 CPU 核数），每项达到它的通过线；切回已编过的提交时产物可复现部分与冷编逐字节一致 | 速度声明没有基准、判不了对错；单次测量在负载噪声下不可比 | 实测 | 待实现 |

## 内层细节

| 编号 | 情形 → 预期 | 防什么错 | 验证 | 状态 |
| --- | --- | --- | --- | --- |
| A1.1 | 第一个词既不是 `xcodebuild` 也不是 `cargo`（`xcrun xcodebuild`、绝对路径、`swift`）、没有参数 → 退出码 64 并提示正确写法或用法 | 把别的命令当编译执行 | 单元 | 已实现 |
| A1.2 | 带 `-derivedDataPath`、`-archivePath`、`-resultBundlePath` → 每个丢掉并各提示一行，其余参数顺序不变 | 丢参数时多吃或少吃一个值，参数错位 | 单元 | 已实现 |
| A1.3 | 注入的参数恰好是缓存设置 + 槽里的 `-derivedDataPath`，加上 worktree 的 `.agents/agent-build/output/` 里的 `-resultBundlePath`，archive 时再加那里的 `-archivePath`；不含其他编译设置 | 越界改设置；漏注入 `-derivedDataPath` 而写进 Xcode 默认目录 | 单元 | 已实现 |
| A1.4 | 在不是 git 仓库的目录运行 → 退出码 64，说明需要 git 仓库 | 在任意目录乱建槽 | 集成 | 已实现 |
| A1.5 | 在 worktree 子目录里运行 → xcodebuild 的工作目录是槽里同一子目录；输出路径改写成 worktree 子目录下的路径 | 34% 的工程在子目录，这条路径零测试；算错时 xcodebuild 在槽根目录运行，找不到工程 | 集成 | 已实现 |
| A1.7 | `-workspace`、`-project`、`-xctestrun` 的值是 worktree 里的绝对路径（含经符号链接的写法）→ 改写成槽里的同一路径，各提示一行；worktree 之外的路径不动；指向 worktree 的 `.agents/agent-build/output/` 的（绝对或相对）→ 给 xcodebuild 这个 worktree 里的绝对路径，不提示（槽里没有这份） | 7% 的 CI 用 `$GITHUB_WORKSPACE/…` 指工程；原样传过去编的是 worktree 里的工程，同步白做，G1/G2 悄悄失效；output 里的 `.xctestrun` 被改指到槽里不存在的文件 | 单元；集成 | 已实现 |
| A1.8 | 带 `-clonedSourcePackagesDirPath` → 和其他输出位置参数一样丢掉并提示一行，包检出留在槽里 | 指向槽外时包在每次的新路径上编，缓存不命中 | 单元 | 已实现 |
| A1.9 | 运行目录只是被一个 git 仓库包着、没有被它跟踪（用 git 管理的 home 下一个没用 git 的项目）→ 退出码 64，说明 git 没有跟踪这个目录，不建槽，不往那个仓库里写 output；同一仓库被跟踪的子目录照常编译 | 把外面整个仓库当成项目，home 里所有未跟踪的文件（下载、文档）被复制进槽 | 集成 | 已实现 |
| A2.1 | 槽目录名 = origin 最后一段 + 地址哈希 8 位；fork 同名不撞；没有 origin 时用主仓库 git 目录算；同一仓库的各 worktree 得到同一个名字 | 不同项目共用一个槽（结果错），或同一项目分到两个槽（变冷） | 单元 | 已实现 |
| A3.1 | 解析 `git status --porcelain -z`：首条以空格开头、文件名含空格、空输出 | 已踩过的"路径丢首字符" | 单元 | 已实现 |
| A4.1 | 槽的 `.git` 是空目录或只有 `HEAD`（克隆中途被杀），缓存目录又在另一个 git 仓库里（home 用 git 管理）→ 退出码 0，槽重新克隆、HEAD 等于 worktree 的提交、逐字节相同；外面那个仓库的 HEAD、reflog、status、index、未提交的改动和根目录文件都不变。外面没有仓库时同样下一次就恢复 | 按目录找仓库时 git 越过坏掉的槽找到外面的仓库，把它切到项目提交、丢掉它未提交的改动、把项目文件写进它的根目录；没有外面的仓库时永远报 not a git repository | 集成 | 已实现 |
| A4.2 | 像 `git commit -a` 的 pre-commit hook 那样带着 `GIT_INDEX_FILE=<worktree>/.git/index.lock` 和 `GIT_DIR` 运行，槽要切提交 → 退出码 0，`index.lock` 逐字节不变，槽与 worktree 逐字节相同 | 调用方仓库的环境变量跟进槽，槽的 checkout 改写了正在做的那次提交 | 集成 | 已实现 |
| A4.3 | 被杀的 git 在槽或子模块里留下锁文件（`index.lock`、`HEAD.lock`、`refs/heads/<分支>.lock`、子模块的 `index.lock`），槽要切提交，或同一提交下要把文件还原成 HEAD 的 → 第一次就退出码 0，锁文件已删，槽不重新克隆（`.git` 的 inode 不变），逐字节相同 | git 被硬杀后锁文件留在槽里，之后每次运行都报 git 的 "Unable to create index.lock"，退出码 125，只能手动删 | 集成 | 已实现 |
| A4.4 | 同步修不好的损坏：槽的 index 被截断、HEAD 指向的对象丢了（同一提交，不会触发切提交），或再加上槽里有只读目录 → 退出码 0，输出一行说明槽重建、这次从冷开始，逐字节相同；下一次不再重建 | 断电、磁盘错误留下的坏槽让之后每次运行都失败；只读目录让删除重建本身也失败 | 集成 | 已实现 |
| A4.5 | 同步时槽里的 git 还在跑，agb 被 kill -9 → 下一次运行打印在等被杀的那个 agb，等这个 git 退出后再接管，退出码 0，逐字节相同 | 留下的 git 还在写 index，后来者拿到槽就失败，或删掉它的锁后两个 git 同时写槽 | 集成 | 已实现 |
| A4.6 | 同步中收到 SIGTERM → 正在跑的 git 跑完后不再在槽里启动 git，退出码 143；下一次运行成功 | aq 先发 SIGTERM、10 秒后对进程组发 SIGKILL：SIGTERM 之后才启动的 git 没收到它，被 SIGKILL 杀掉时留下锁文件 | 集成 | 已实现 |
| A5.2 | 不同项目的锁路径不同，同项目的相同 | 误用全局锁，不同项目互相等 | 单元 | 已实现 |
| A6.1 | 退出码映射：参数错误 64（同 xcodebuild）、同步失败 125（同 env、timeout 的包装器自身失败）、编译失败原样传递、被信号终止时为 128 + 信号号；直通时就是工具自己的（A33） | CI 按退出码误判 | 单元 | 已实现 |
| A7.1 | 汇总行字段：结果、槽、同步耗时、编译耗时、命中/未命中、日志位置 | 字段缺失或格式变化，依赖它的 agent 读不到 | 单元 | 已实现 |
| A7.2 | 从录制的结果包 JSON 读出：错误和警告及其位置（行列从 0 转成从 1 数，路径百分号解码）、失败的测试和原因、Xcode `BuildOperationMetrics` 里的命中/未命中计数、按 target 汇总的未命中任务 | 位置差一行、把非缓存计数算进去、按 target 归错 | 单元 | 已实现 |
| A7.3 | 从录制的 build log 的各节耗时切出阶段：解析依赖、依赖图、规划、执行，加起来等于总耗时 | 节名识别错，耗时归错阶段 | 单元 | 已实现 |
| A7.4 | Xcode 警告缓存需要 explicit modules 时，找出 Swift 编译任务都没有缓存提示的 target；没有警告时不报 | 漏报 P4，或在缓存正常时误报 | 单元 | 已实现 |
| A7.5 | 路径改写只在路径边界：槽路径 → worktree 路径；前缀相似的其他路径、DerivedData 路径不动；worktree 路径含空格；槽路径一开始就按 Xcode 的写法记（`/private/var/…` 记作 `/var/…`） | agent 去改槽里的文件，或路径被改坏 | 单元；集成 | 已实现 |
| A7.7 | 按动作给出路径，都在 worktree 的 `.agents/agent-build/output/` 下：有结果包就给结果包；build、test 成功且这次编出了产物 → 产物目录，说明"被这个 worktree 下次 agb 编译替换"，里面的 `.xctestrun` 只来自这次运行（A14.2）；archive 成功 → .xcarchive，不给产物；没编译的（test-without-building）不给产物；编译失败只给结果包 | 给出不存在、不对或会被别人改写的路径 | 单元 | 已实现 |
| A19.1 | 只有产出同类东西的运行才替换它：在子目录运行 → output 仍在 worktree 根；上次中断留下的 `.staging/` 在这次开头删掉；test-without-building 用 output 里的 `.xctestrun` 跑 → 产物不变，结果包和日志换成这次的（这是两段式第二段的推荐写法；按 scheme 跑的见 A14.1）；archive → 删掉旧的 .xcarchive、留下这次的，产物不变 | 两段式测试的第二段删掉了它要测的产物；半份产物被当成完整的 | 集成 | 已实现 |
| A19.2 | Swiftfin 模拟器 build：把 1.1G 产物克隆进 output 多花的时间 ≤ 1 秒（假设，依据单独测克隆 0.43 秒）；worktree 在另一个卷（`hdiutil` 建的磁盘映像）上 → 退回普通复制，产物完整，退出码 0。2026-11-21 实测：克隆 2440 个文件 0.44～0.47 秒，空编译时编译结束后的全部收尾 1.1 秒；跨卷 SampleApp 退出码 0、产物完整 | 克隆退化成全量复制，拖慢每次编译；跨卷时直接失败 | 实测 | 已实现 |
| A13.1 | 容器按仓库根算：`-workspace`/`-project` 的值（相对路径按调用目录补全、去掉 `.`、`..` 和末尾斜杠；指向 worktree 的绝对路径按已改指的槽路径算；仓库外的保持绝对路径），都没有时是调用目录；每个容器一份 `<槽>/DerivedData/<容器名>-<哈希 8 位>`（`.xcworkspace`、`.xcodeproj` 去掉扩展名，仓库根叫 `root`），`products_for` 也按容器分；编译缓存仍是槽里一份。根目录编 workspace、`Modules/` 里编包 → 两个不同的 DerivedData，同在槽的 `DerivedData/` 下；另一个 worktree 编同一个容器 → 同一个；在 `Modules/` 里用 `-workspace ../App.xcworkspace` → 和根目录的一样 | 两个容器共用一个 DerivedData 互相作废；同一容器换个写法或换个 worktree 就分到新的、冷的 DerivedData | 单元；集成 | 已实现 |
| A14.1 | 槽里 `products_for/<容器目录名>` 记着这个容器的 DerivedData 里的测试产物是谁编的（身份同 `synced_for`）：某 worktree 的 build-for-testing 或 test 成功后写成它；它自己的普通编译不动；别的 worktree 任何编译开始前就删掉；它自己的 build-for-testing 失败不写。按 scheme 的 test-without-building（含 `-only-testing`、`-skip-testing`）在记录不是自己时退出码 64，一行 `agb: refused:` 点名本 worktree output 里的 `.xctestrun`（没有就说先 build-for-testing），不同步、不调用 xcodebuild；带 `-xctestrun` 或 `-testProductsPath` 的不受影响。逐一覆盖六种顺序（A 是最后跑 twb 的一方）：A bft→B bft、B bft→A build、A bft→B build、B test → 拒绝；A bft、A bft→A build → 照跑 | 别人插队编过测试或任何东西后，按 scheme 跑到别人的测试并通过；单个 worktree 正常的两段式被误挡 | 单元；集成 | 已实现 |
| A14.2 | 每次会编译的 xcodebuild 运行开始前，在槽锁内删掉这次容器的 `<槽>/DerivedData/<容器>/Build/Products/*.xctestrun`：B build-for-testing 后 A 普通 build → A 的 output 里没有 `.xctestrun`，B 的不变；A 再 build-for-testing → 有 A 自己的 | 普通 build 把别人留下的 `.xctestrun` 复制进调用方 output，用它跑测到别人的测试；代价：普通 build 之后直接 test-without-building 会报找不到，而不是跑旧产物（原生 xcodebuild 会跑上次留下的） | 集成 | 已实现 |
| A14.3 | `-testProductsPath` 的相对路径按调用方所在目录补成绝对路径（build-for-testing 和 test-without-building 都是，含子目录和 `../`）；worktree 里的绝对路径原样传，不改指向槽 | 相对路径按槽里的目录解析，测试产物落进同项目所有 worktree 共用的槽，被别人覆盖或调用方找不到 | 单元；集成 | 已实现 |
| A7.9 | 读 JSON：对象、数组、带转义和 Unicode 的字符串、数字、布尔、null；残缺或多余的输入返回空，不崩溃 | 结果包读坏了让 agb 崩溃或读错 | 单元 | 已实现 |
| A7.10 | 退出码 0、结果包里却记着错误（构建脚本打印 `error:` 后以 0 退出）→ 这些错误每条一行 `agb: error that did not fail the build: …`，没有编译器格式的 `error:` 行，汇总行 `errors=0`、警告数不变；退出码非 0 时错误照旧按编译器格式输出并计数 | 编译成功却报 `errors=2`，agent 或 CI 按错误数误判失败、去修不需要修的东西 | 单元；集成 | 已实现 |
| A8.1 | 配置解析：`键: 值` 和 `#` 注释；嵌套、未知键、非法大小 → 报错带行号；XDG 环境变量改变配置位置 | 语法边角（外层只抽一种错） | 单元 | 已实现 |
| A16.1 | 配置 `cache_limit: 1M`：编完这个项目的缓存超过 1M → 删掉它，汇总行前输出一行说明；没超过 → 不动；另一个项目的缓存不受影响；大小按二进制单位（1G = 1024³ 字节）、按占用的磁盘块计 | 超限不清理、清错项目、单位算错 | 单元；集成 | 已实现 |
| A11.1 | 项目文件解析：`ignored_inputs:` 下的 `- 路径`，引号和注释；绝对路径、`..`、仓库根目录、未知键、缩进不对 → 报错带行号 | 越出仓库的路径被同步，或写错被悄悄忽略 | 单元 | 已实现 |
| A11.2 | 从编译输出里找出槽内路径：引号包围（含 rustc 的反引号）、`文件:行:列`、括号里、含空格；路径后直接跟空格和文字（`<路径> is missing: …`）时取 worktree 里存在的最长部分，都不存在就不算；前缀相似的其他目录不算；同一路径只算一次 | 漏掉缺失的文件，或把别的路径当成槽内路径；构建脚本、Run Script 自己写的报错（路径后跟说明文字）和 rustc 的 `include_bytes!` 报错不点名（实测 3 种都漏） | 单元 | 已实现 |
| A11.3 | 报错带着槽路径、worktree 里有、槽里没有的文件 → 按声明后能带进来的路径列出：子模块里被忽略目录深处的文件列它最上层缺失的目录（整个 `.xcframework`）；被跟踪的符号链接列它指向的被忽略路径；嵌套仓库里的列嵌套仓库目录；worktree 里也没有的不列；照列出的声明后不再列，文件进槽 | 只在超级仓库问 git，子模块里的路径 git 直接报错，永远不点名（acme-ios 1.37 的 SDK）；点名报错里的头文件，照着声明只带进一个文件；点名符号链接本身，声明后仍是断链 | 集成 | 已实现 |
| A11.4 | 两个 worktree 声明同一个被忽略文件：大小、修改时间相同而内容不同 → 换到 B 后槽里是 B 的内容；B 的文件内容不同、修改时间早于 A 上次编译 → 槽里是 B 的内容，且修改时间晚于这次同步开始；内容相同、修改时间不同，来回切换 → 槽里的副本不重写、修改时间不变；同一 worktree 里同大小的改动又把修改时间改回原值 → 跟上 | 按大小和修改时间跳过时，换 worktree 后槽里留着上一个 worktree 的内容；把 worktree 的旧修改时间带进槽，cargo 和 Swift 编译器不重编，编出上一个 worktree 的结果（实测两种都复现） | 集成 | 已实现 |
| A25.1 | 解析 cargo 参数：跳过 `+工具链`、子命令前的选项和它们的值找到子命令，认得别名（`b`、`t`）；编译类进槽，`clean`、`clippy --fix`、其余子命令和没有子命令的直通；`--target-dir`、`--message-format`（两种写法）连同值丢掉，`--` 之后不动；`--message-format=json` 插在子命令后；清空的 wrapper 变量恰好 4 个；`--manifest-path` 两种写法都能改指 | 丢参数时错位；把 `--` 后程序的参数当成 cargo 的；漏清某个 wrapper | 单元 | 已实现 |
| A21.1 | 用录制的真 cargo JSON：错误、警告取主 span，相对路径按工作区根补成绝对路径，依赖的绝对路径不动；note 和 "for more information" 不算诊断；没有 span 的链接错误照样算错误；非 JSON 行不是消息；测试框架输出里取出失败的测试和 panic 位置 | 位置差一行、指到次要 span、漏报链接错误 | 单元 | 已实现 |
| A21.2 | 按 Cargo 的 `fresh` 数复用和重编，本项目重编的包每个只记一次；包 id 省略包名（目录名即包名）时取目录名；汇总行字段 | 计数错、把依赖算成本项目；rust-sdk 上显示成 `0.0.0` | 单元 | 已实现 |
| A26.1 | 产物只取本项目包的 bin、staticlib、cdylib、dylib 的最终文件，不取 `.rlib`、`deps/`、构建脚本、测试框架、依赖 | 拷进中间产物或依赖 | 单元 | 已实现 |
| A9.1 | 依赖检查：Cargo.toml 里只有 workspace 内部 crate，core 没有任何依赖；加第三方依赖或让 core 依赖 sys 时失败 | 有人加了第三方依赖，或 core 开始做 IO | 集成 | 已实现 |
| A9.2 | 用例表核对：已实现的单元/集成用例必须有标了编号的测试，代码里的编号都在表里，tests/ 里的测试都有标注；任一不满足时失败 | 用例表和测试脱节 | 集成 | 已实现 |
| A29.1 | Mach-O 头部：thin 64 位、fat（含 fat64）里每个切片的 `LC_RPATH` 都取出；不是 Mach-O、头部截断、加载命令越界时不报错、按"没有 rpath"处理；以槽产物目录开头（整段路径匹配，`Products2` 不算）的 rpath 换成软链前缀，其余不动；软链名同一 worktree 不变、不同 worktree 不同，且一定比槽产物前缀短；读出每个切片的平台，所有切片都为真机（iOS、tvOS、watchOS、visionOS）编的才算不在本机运行，有一个切片是 macOS、Catalyst、模拟器或没写平台的都算；`codesign -dvv` 的输出分出 ad-hoc、未签名、证书（取第一条 Authority）；证书的 SHA-1 与 FIPS 180-4 的例子一致 | 漏掉某个切片或包，越界读崩溃，误改不相干的 rpath，新路径更长导致放不下；跳过了会在本机运行的文件；把证书签的当成 ad-hoc 重签，或用错证书 | 单元 | 已实现 |
| A29.2 | 假 xcodebuild 编出一个动态库和一个 rpath 指向槽、加载它的可执行文件：worktree A 编完、B 用不同内容编进同一个槽后，运行 A 的 output 里的可执行文件 → 打印 A 的内容；rpath 指向 `<槽>/out/<哈希>`，软链指向 A 的 `output/Products`，签名校验通过，槽里的原件没变 | 产物运行时加载槽里别的 worktree 的库；改坏签名；改到槽里的原件 | 集成 | 已实现 |
| A29.3 | rpath 指向槽但被指向的目录为空，或根本没有指向槽的 rpath → output 里的文件与槽里逐字节相同，不建软链，输出与现在相同 | 不触发的项目（acme-ios 现状）被改动、变慢或多出输出 | 集成 | 已实现 |
| A29.4 | 软链位置被一个普通文件占着 → 输出 `agb: cannot copy the products` 并带原因，没有 `products=` 行，output 里没有残留的 `.staging` | 改写失败却交出一半改过的产物 | 集成 | 已实现 |
| A29.5 | 假 xcodebuild 编出的 App 用本机钥匙串里的开发证书签名（模拟设了团队的 macOS Debug 产物）：A 编完、B 编进同一个槽后，运行 A 的 output 里的可执行文件 → 打印 A 的内容；rpath 指向 `<槽>/out/<哈希>`；签名校验通过，仍是证书签名、团队不是 `not set`。本机没有有效的签名身份时跳过并说明 | 证书签的产物原样交出、运行时加载槽里别的 worktree 的库（2026-12-09 实测的 2.2）；被改签成 ad-hoc，丢了团队和 entitlements | 集成 | 已实现 |
| A29.6 | App 用一张只在临时钥匙串里的自签名证书签（agb 找不到它）→ 退出码 0，有一行 `agb: …App.app still loads libraries from the slot…` 并带证书名，照常给 `products=`；output 里的文件与槽里逐字节相同，仍是原证书签名，不建软链 | 证书重签不了时让整次编译失败，或交出改了一半、签名坏了的产物，或什么都不说 | 集成 | 已实现 |
| A29.7 | 为 iPhone 编的已签名 App，rpath 指向槽且目录非空 → output 里的文件与槽里逐字节相同，不建软链，没有多出的输出 | 去改不会在本机运行的真机包，白白重签，甚至签坏 | 集成 | 已实现 |
| A30.1 | 换手判断：记录与这次的 worktree 路径和 `.git` inode 都相同才不清，没有记录（新槽、老槽、同步中断）也清；被忽略路径的去留：声明的和声明目录里的保留，含声明路径的目录逐层往下，名字只是前缀相同的删；子模块只取它路径下的声明 | 同一路径的新克隆被当成同一个 worktree；`gen` 被当成 `generated` 的上级而误留或误删 | 单元 | 已实现 |
| A30.2 | 换到 B 的同步中途失败（声明的输入读不了，退出码 125）后，A 再编 → 槽里 A 之前留下的被忽略文件也被清掉 | 半途中断后记录还写着 A，A 以为槽仍是自己的，不清 | 集成 | 已实现 |
| A30.3 | 槽里一个被忽略的独立嵌套仓库，换 worktree 后仍在；B 里未跟踪的嵌套仓库照旧不进槽 | 清理把独立仓库当成被忽略文件删掉；N14 的行为被改 | 集成 | 已实现 |
| A30.4 | 构建脚本往源码树写被 git 忽略的文件：主仓库的包只在文件缺失时写、`rerun-if-changed` 只列它自己和 `marker.txt`，子模块里的库每次都写、不打 `rerun-if` → A 编过，换到同一提交的 B 编成功、内容正确；B 再编 `rebuilt=0`；A 改了 marker 后换回 A，生成的是 A 的内容；清单解析：`build = "路径"`、默认 `build.rs`、`build = false`、虚拟工作区、别的表里的 `build` | 清理删了生成物，Cargo 在 `target/` 里的记录却说脚本跑过，不再生成，此后每次编译都失败 | 单元；集成 | 已实现 |
| A30.6 | 项目在 `keep_generated` 里列出主仓库的 `venv` 和子模块里的 `External/SDK/Old.xcframework`：A 编完、槽里留下 A 的各种被忽略文件，换 B 编 → 列出的两处原样在（ctime、inode 不变），没列的照清；输出一行 `agb: kept 2 generated paths made by <A>'s build`，末尾列出这两个路径；B 再编不再输出这行 | 保留的生成物被删了重做，或被重写，换 worktree 仍付重编代价；没列的生成物借机留下（重犯 A30）；留用了别人的生成物却没有任何输出，编错时无从查起 | 集成 | 已实现 |
| A30.7 | 项目文件解析：`ignored_inputs` 与 `keep_generated` 两个列表可交替出现、各自累加，`not_cleared` 是两者之和；`keep_generated` 的路径同样不能是绝对路径、含 `..`、写在同一行；与 `ignored_inputs` 的路径相同、在其内或包含它时报错并带行号，名字只是前缀相同的不算；kept 行：空列表不输出，单复数正确，列出全部路径 | 同一路径既镜像又保留，镜像覆盖了槽里生成的；配置写错静默生效 | 单元 | 已实现 |
| A30.5 | 构建脚本只写 `OUT_DIR` 的工程，A → B → A 换 worktree 每次 `rebuilt=0`，槽里 `build.rs` 的修改时间不变 | 为了 A30.4 让守规矩的工程每次换 worktree 都重编 | 集成 | 已实现 |

## 价值验证

A10 的通过线。条件：同一台 Apple Silicon Mac，只装一个 Xcode，接电源；开跑前 load average 低于 CPU 核数，暂停其他重任务；Spotlight 排除槽和基准用的 DerivedData；基准和 agb 交替跑，各 3 次取中位数，同时记最大最小；每个 app 固定一个提交。主测 Swiftfin，NetNewsWire 复测 V1、V3、V4。通过线里标"假设"的数，第一次实测后按数据定。

| 编号 | 声明 | agb 的做法 | 基准 | 通过线 |
| --- | --- | --- | --- | --- |
| V1 | 新 worktree 首编（G2） | 槽已在提交 C 编过，新 worktree 也在 C | 裸 xcodebuild，新 DerivedData，不开编译缓存 | ≤ 基准的 50%（假设） |
| V2 | 差 1、10、50 个提交的新 worktree（G2） | 槽在 C，worktree 在 C~1、C~10、C~50 | 同 V1 | 每档都比基准快；记命中率 |
| V3 | A → B → A 切回（G5、S3） | 槽里依次编 A、B、A | 冷编 A | 切回 A 时可缓存任务命中率 ≥ 95%；产物可复现部分与冷编逐字节一致 |
| V4 | 同一 worktree 改一个文件（G1） | 改一个模块里的函数实现再编 | 裸 xcodebuild 用这个 worktree 自己热的 DerivedData | agb − 基准 ≤ 基准的 10%（假设） |
| V5a | 持久 runner 上的新分支（G4） | 槽已热；新的浅克隆，切到比主分支多 1 个提交的新分支 | 同 V1 | 同一个槽；耗时在 V2 的 C~1 档 ±20% 内；依赖 A18 |
| V5b | 临时 runner：槽每次都冷 | 新浅克隆加空槽 | 同一新克隆上裸 xcodebuild 冷编 | agb 多出的时间 ≤ 冷编的 5%（假设），否则 README 写明临时 runner 上不用 |
| V6 | 两个 worktree 轮流编的代价（N11） | 两个 worktree 交替 3 轮 | 各自热的 DerivedData | 只记录每次切换多花几秒，写进文档 |
| V7 | 被忽略的大目录每次同步的开销 | 声明一个 10 万文件、约 500 MB 的合成目录，不改代码连续同步 5 次 | 设计里 2 万文件首次 2.2 秒、之后 0.8 秒 | 记录耗时；超过 5 秒（假设）就用这个目录实测并行读和另存同步记录两种做法（S2 开销） |
