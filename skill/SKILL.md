---
name: agent-build
description: 在 worktree 里跑 xcodebuild 或 cargo 时使用，写成 `agb xcodebuild ...`、`agb cargo ...`；编译慢、要给 Xcode 工程提速时也用。
---

# agb

agb 把当前 worktree 的内容同步进这个项目固定路径的槽（一份 git 克隆，加上常驻的 DerivedData 或 cargo 的 target 目录），在槽里跑 xcodebuild 或 cargo，所以换 worktree、切回编过的提交都能复用上次的结果。参数照原工具写；输出位置归 agb 管。

## 用哪个命令

任何 `xcodebuild`、`cargo` 命令前面都加 `agb`，不用先判断：

| 调用 | agb 做什么 |
| --- | --- |
| xcodebuild 带 `-scheme`（或 `-xctestrun`、`-testProductsPath`）的 build、test、archive、build-for-testing、test-without-building、analyze，或不写动作 | 在槽里编，按下面「跑一次编译」处理。两段式测试的第二段写成 `agb xcodebuild test-without-building -xctestrun <build-for-testing 给的 products= 目录里的 .xctestrun> -destination ...` |
| cargo 的 build、check、test、bench、run、doc、clippy、rustc | 同上 |
| 其余：`-list`、`-showBuildSettings`、`-version`、`-exportArchive`、`-create-xcframework`、`-resolvePackageDependencies`、只有 `clean` 的；cargo 的 fmt、add、update、`clippy --fix`、clean、metadata、install 等 | 先打一行 `agb: not a slot build; running as is: ...`，然后在当前目录原样执行，和不加 agb 一样：参数、环境、输出、退出码都是工具自己的 |

本机装了 aq 时，经它排队：`aq run -- agb xcodebuild <参数>`、`aq run -- agb cargo <参数>`（排队和等待按 agent-quay skill）。

clean 原样执行，清的是 worktree 自己的，不碰槽；编译结果不对时先看错误行，不靠 clean。

## 跑一次编译

1. 在 worktree 或它的子目录里，照平时的参数在 `xcodebuild` 或 `cargo` 前面加 `agb`。完成判据：拿到退出码。
2. 按「输出和退出码」处理 stderr 里的行：先看编译器格式的错误和 `agb: test failed:`，再看最后一行汇总。`cargo run`、`bench` 的程序输出原样在 stdout。完成判据：汇总行是 `agb: ok`；或每个错误、每个失败的测试都已在 worktree 里修掉并重新编过。
3. 要用产物时，从 `agb: products=`、`agb: archive=` 给的路径取。它们在这个 worktree 的 `.agents/agb/output/` 下（xcodebuild 在 `Products/`；cargo 在 `target/`，路径与 target 目录里相同，如 `target/debug/libfoo.a`），只会被这个 worktree 下一次产出同类东西的运行替换；要长期留的复制出来。cargo 只有 `build`、`rustc` 交产物，只交本项目的库和程序（`.a`、`.dylib`、可执行文件），`check`、`test` 不动上次的产物。完成判据：拿到了要用的产物路径。

改代码只在 worktree 里改：槽每次运行都会被同步成 worktree 的样子，在槽里改的东西下一次就没了。换了 worktree，槽里上一个 worktree 编出来的被 git 忽略的文件（生成代码、venv 等）会被清掉，只留这个 worktree 在 `ignored_inputs` 里声明的和 `keep_generated` 里列出的；所以换 worktree 后第一次编译会重新跑生成步骤，较慢，属正常。重新生成很慢、生成步骤自己会核对版本、且每个会读它的编译（各 scheme、单独编的包）都会先跑这个步骤的路径，可以提议项目把它列进 `keep_generated`（不要自己替项目判断它安全）。

## 输出和退出码

终端只有 agb 整理过的行，路径已换回 worktree 里的路径，完整输出在 `log=` 的日志里。`agb:` 开头的行自带下一步，照做即可；下面两行另有要注意的：

| 输出 | 下一步 |
| --- | --- |
| `agb: xcodebuild stopped before building; ...` | 前面的 `error: xcodebuild encountered an error (N)` 只是占位，原因在后面跟的原始输出末尾；要跑准备脚本时在 worktree 里跑 |
| `agb: kept N generated paths made by ...` | 编错且错误涉及这些路径时，告诉用户：这条路径的生成步骤可能没核对版本，不该列进 `keep_generated` |

| 退出码 | 意思 |
| --- | --- |
| 64 | agb 没开始编译：参数写错，或当前目录进不了槽；照 `agb:` 那行改 |
| 125 | 同步槽失败，没有编译；把错误行转告用户，常见原因是子模块本机拿不到 |
| 128+N | 被信号 N 中断，已停掉整组子进程；需要就重跑 |
| 其他 | xcodebuild、cargo 自己的退出码 |

## 出错时

| 现象 | 怎么办 |
| --- | --- |
| 找不到 `agb` | 告诉用户在 agent-build 仓库里跑 `just install` |
| 行为和这里写的不一样，或 stderr 有 `agb: this agb is … but … is at …` | 装的 agb 和这份说明不是同一版：`agb --version` 看装的是哪个提交，告诉用户在 agent-build 仓库里跑 `just install` |
| 磁盘不够，或用户问 agb 占了多少 | `agb slots` 列出每个槽的占用、闲置时间和最后用它的 worktree（已删的标 `(gone)`）；要删哪些交给用户定，定了用 `agb slots remove <槽>...`，不要直接删目录。程序要读这份清单时用 `agb slots --json`，每个槽一行 JSON，顺序相同；没有记录的 `idle_s`、`worktree` 是 `null`，没有槽时不输出，读不了槽目录时退出码 1 |
| 想知道谁在编译、有几次在等 | `agb builds`；程序要读时加 `--json`，每个编译一行，没有编译时不输出，读不了时退出码 1 |

## 给工程提速

Xcode 工程编译慢、输出里有 `agb: phases`、`top misses`、`uncached Swift`、`rewritten by the build` 行，或不用 agb 编译又要多个 worktree 共享编译结果时，读 [speed.md](references/speed.md)。
