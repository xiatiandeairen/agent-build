---
name: agent-build
description: agb 在固定的构建槽里编译 Xcode 工程和 Rust 项目：在 worktree 里跑任何 xcodebuild 或 cargo 命令时使用，写成 `agb xcodebuild ...`、`agb cargo ...` 代替直接调用，会编译的进槽，其余原样执行；编译慢、缓存命中低、要给工程提速时也用。
---

# agb

agb 把当前 worktree 的内容同步进这个项目固定路径的槽（一份 git 克隆，加上常驻的 DerivedData 或 cargo 的 target 目录），在槽里跑 xcodebuild 或 cargo，所以换 worktree、切回编过的提交都能复用上次的结果。参数照原工具写；输出位置归 agb 管。

## 用哪个命令

任何 `xcodebuild`、`cargo` 命令前面都加 `agb`，不用先判断：

| 调用 | agb 做什么 |
| --- | --- |
| xcodebuild 带 `-scheme`（或 `-xctestrun`、`-testProductsPath`）的 build、test、archive、build-for-testing、test-without-building、analyze，或不写动作 | 在槽里编，按下面「跑一次编译」处理。两段式测试的第二段写成 `agb xcodebuild test-without-building -xctestrun <build-for-testing 给的 products= 目录里的 .xctestrun> -destination ...`；按 `-scheme` 写时，只要同项目别的 worktree 在这之后编过，agb 会以 64 拒绝（否则跑到的是别人的测试），照提示改用 `-xctestrun` 或重新 build-for-testing |
| cargo 的 build、check、test、bench、run、doc、clippy、rustc | 同上 |
| 其余：`-list`、`-showBuildSettings`、`-version`、`-exportArchive`、`-create-xcframework`、`-resolvePackageDependencies`、只有 `clean` 的；cargo 的 fmt、add、update、`clippy --fix`、clean、metadata、install 等 | 先打一行 `agb: not a slot build; running as is: ...`，然后在当前目录原样执行，和不加 agb 一样：参数、环境、输出、退出码都是工具自己的 |

本机装了 aq 时，经它排队：`aq run -- agb xcodebuild <参数>`、`aq run -- agb cargo <参数>`（排队和等待按 agent-quay skill）。

clean 原样执行，清的是 worktree 自己的，不碰槽；编译结果不对时先看错误行，不靠 clean。

## 跑一次编译

1. 在 worktree 或它的子目录里，照平时的参数在 `xcodebuild` 或 `cargo` 前面加 `agb`。输出位置参数不用传，传了会被丢掉并提示：xcodebuild 的 `-derivedDataPath`、`-archivePath`、`-resultBundlePath`、`-clonedSourcePackagesDirPath`，cargo 的 `--target-dir`、`--message-format`（`CARGO_TARGET_DIR` 也不起作用）。完成判据：拿到退出码。
2. 按「输出和退出码」处理 stderr 里的行：先看编译器格式的错误和 `agb: test failed:`，再看最后一行汇总。`cargo run`、`bench` 的程序输出原样在 stdout。完成判据：汇总行是 `agb: ok`；或每个错误、每个失败的测试都已在 worktree 里修掉并重新编过。
3. 要用产物时，从 `agb: products=`、`agb: archive=` 给的路径取。它们在这个 worktree 的 `.agents/agent-build/output/` 下（xcodebuild 在 `Products/`；cargo 在 `target/`，路径与 target 目录里相同，如 `target/debug/libfoo.a`），只会被这个 worktree 下一次产出同类东西的运行替换；要长期留的复制出来。cargo 只有 `build`、`rustc` 交产物，只交本项目的库和程序（`.a`、`.dylib`、可执行文件），`check`、`test` 不动上次的产物。完成判据：拿到了要用的产物路径。

改代码只在 worktree 里改：槽每次运行都会被同步成 worktree 的样子，在槽里改的东西下一次就没了。换了 worktree，槽里上一个 worktree 编出来的被 git 忽略的文件（生成代码、venv 等）会被清掉，只留这个 worktree 在 `ignored_inputs` 里声明的和 `keep_generated` 里列出的；所以换 worktree 后第一次编译会重新跑生成步骤，较慢，属正常。重新生成很慢、生成步骤自己会核对版本、且每个会读它的编译（各 scheme、单独编的包）都会先跑这个步骤的路径，可以提议项目把它列进 `keep_generated`（不要自己替项目判断它安全）。

## 输出和退出码

xcodebuild、cargo 的完整输出写进日志，终端只有 agb 整理过的行，路径都已换回 worktree 里的路径。只标了一个工具的行只有它会出。

| 输出 | 意思 | 下一步 |
| --- | --- | --- |
| `<路径>:<行>:<列>: error: ...` | 编译错误 | 到这个 worktree 路径修 |
| `agb: test failed: <测试>: <原因>` | 测试失败 | 修代码或测试；xcodebuild 的完整信息在 `results=` 的结果包里，cargo 的在 `log=` 的日志里 |
| `agb: xcodebuild stopped before building; the last N lines of its output:` | xcodebuild：还没开始编译就失败了（参数、scheme、工程、依赖解析），上面那行 `error: xcodebuild encountered an error (N)` 只是占位，原因在后面跟的原始输出末尾 | 从这些行找原因；原话叫你跑的准备脚本要在 worktree 里跑，跑完下一次编译会点名要声明的文件；不够就读 `log=` 的日志 |
| `agb: <命令> failed; its output:` | xcodebuild：某个命令（多为构建脚本）失败，Xcode 只记了 "Command … failed with a nonzero exit code"，后面跟这个命令自己的输出 | 从这些行找原因 |
| `agb: the last N lines of cargo's output:` | cargo：失败了但没有编译错误或失败的测试（如构建脚本、链接失败），后面跟 cargo 输出的末尾；有编译错误时，cargo 自己的其他 `error:`（如同时失败的构建脚本）照样列在编译错误后面 | 同上 |
| `agb: waiting for the slot: <谁>` | 同一项目的另一个编译正在用槽 | 等它结束；agb 随后在热槽上增量编译 |
| `agb: building in slot ...; xcodebuild's full output: <日志>`（cargo 是 `cargo's full output`） | 开始编译 | 想看进度就 `tail -f` 这个日志 |
| `agb: rebuilt: <包>, ...` | cargo：这次重编了本项目哪些包 | 时间花在这些包上；同一提交在别的 worktree 编过时应当没有这行 |
| `agb: phases resolve=… graph=… plan=… execute=…` | xcodebuild：各阶段耗时 | 要提速时按 [speed.md](speed.md) 解读 |
| `agb: the build needs files that are in the worktree but not in the slot; ...`，下面跟 `ignored_inputs:` 和 `  - <路径>` 几行 | 编译要的被 git 忽略的文件没声明，槽里没有，所以编译失败 | 把这几行原样追加到仓库根的 `.agents/agent-build/config.yaml`（这个文件提交进仓库），再跑一次 |
| `agb: kept N generated paths made by <worktree>'s build ...` | 换了 worktree，项目 `keep_generated` 里列出的生成物是上一个 worktree 的编译留下的，这次原样用上 | 无需处理；编错且错误涉及这些路径时，告诉用户：可能是这条路径的生成步骤没核对版本、或这次的编译没跑生成步骤，不该列进 `keep_generated` |
| `agb: uncached Swift: ...`、`agb: rewritten by the build: ...` | 工程设置让编译变慢，后面点名 target 或文件，并说该怎么改 | 照行内说的改，细节按 [speed.md](speed.md) 处理 |
| `agb: top misses: <target> <次数>, ...` | xcodebuild：缓存未命中最多的 target | 首次编译或改了这些 target 时属正常；切回编过的提交仍很多时，按 [speed.md](speed.md) 查 |
| `agb: ignored -derivedDataPath ...`、`agb: ignored --target-dir ...` 等 | 输出位置参数被丢掉 | 无需处理 |
| `agb: -workspace <路径> is in the worktree; building the slot's copy ...`（cargo 是 `--manifest-path`） | worktree 里的绝对路径改指向槽里的同一份 | 无需处理 |
| `agb: RUSTC_WRAPPER cleared: ...` 等 | cargo：环境里设的 rustc wrapper（sccache 等）在槽里不生效，复用只由 Cargo 判断 | 无需处理 |
| `agb: cache ... exceeded cache_limit ... and was cleared` | xcodebuild：编译缓存超上限，已清空 | 下一次编译会慢一些，自动回填 |
| `agb: ok\|failed slot=… sync=…s build=…s … errors=… warnings=… log=…` | 汇总，最后一行；中间 xcodebuild 是 `cache hit=… miss=…`，cargo 是 `units fresh=… rebuilt=…`（复用和重编的编译单元数）。失败是因为缺被 git 忽略的文件时，末尾还有 ` next: list N git-ignored paths under ignored_inputs in .agents/agent-build/config.yaml and run again: <路径>, ...` | 有 `next:` 就照它把路径加进 `ignored_inputs` 再跑；警告只计数，要看内容读结果包或日志 |
| `agb: this agb is <提交> but <源码检出> is at <提交> ...` | 装的 agb 比源码检出旧，skill 说的行为它可能还没有 | 告诉用户在 agent-build 仓库里跑 `just install`；这次结果照常用 |

| 退出码 | 意思 | 下一步 |
| --- | --- | --- |
| 0 | 编译成功 | 继续 |
| 64 | agb 没有开始编译：参数写法错（与 xcodebuild 自己的参数错误同码），或当前目录进不了槽（不在 git 仓库里、仓库还没有提交、目录没被 git 跟踪） | 照 stderr 里 `agb:` 那行做，它说明是哪一种、下一步怎么走（经 aq 时这行在 aq 的 log 里） |
| 125 | 同步槽失败，这次没有编译 | 把错误行转告用户；常见原因是子模块本机拿不到 |
| 127 | 找不到 xcodebuild 或 cargo | 告诉用户检查 Xcode 安装和 `xcode-select`，或 Rust 工具链 |
| 128+N | agb 收到信号 N 被中断，已停掉整组子进程 | 需要就重跑 |
| 其他 | xcodebuild、cargo 自己的退出码（cargo 编译失败、测试失败是 101） | 按错误行处理 |

## 出错时

| 现象 | 怎么办 |
| --- | --- |
| 找不到 `agb` | 告诉用户在 agent-build 仓库里跑 `just install` |
| 行为和这里写的不一样 | `agb --version` 看装的是哪个提交，告诉用户在 agent-build 仓库里跑 `just install` |
| 磁盘不够，或用户问 agb 占了多少 | `agb slots` 列出每个槽的占用、闲置时间和最后用它的 worktree（已删的标 `(gone)`）；要删哪些交给用户定，定了用 `agb slots remove <槽>...`，不要直接删目录 |

## 给工程提速

Xcode 工程编译慢、缓存命中低、或输出里有 `precondition` 行时，读 [speed.md](speed.md)：怎么从 agb 的输出判断时间花在哪，以及工程层面哪些改法有实测收益、哪些不值得做。
