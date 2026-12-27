---
name: agent-build
description: 在 worktree 里跑 xcodebuild 或 cargo 时使用，写成 `agb xcodebuild ...`、`agb cargo ...`；编译慢、要给 Xcode 工程提速时也用。
---

# agb

agb 把当前 worktree 的内容同步进这个项目固定路径的槽（一份 git 克隆，加上常驻的 DerivedData 或 cargo 的 target 目录），在槽里编译，所以换 worktree、切回编过的提交都能复用上次的结果。

## 怎么调用

- 任何 `xcodebuild`、`cargo` 命令前面都加 `agb`，参数照原工具写，不用先判断：不进槽的命令（`-list`、`clean`、`cargo fmt`、`cargo clippy --fix` 等），它打一行 `not a slot build` 后在当前目录原样执行。
- 本机装了 aq 时经它排队：`aq run -- agb xcodebuild <参数>`。
- 输出位置归 agb 管，不传 `-derivedDataPath`、`--target-dir`。
- 两段式测试：第二段写成 `agb xcodebuild test-without-building -xctestrun <build-for-testing 给的 products= 目录里的 .xctestrun> -destination ...`。
- 只在 worktree 里改代码：槽每次运行都会被同步成 worktree 的样子。
- 编译结果不对时先看错误行；`clean` 清的是 worktree 自己的，不碰槽。

## 看结果

- 成没成功：最后一行汇总是 `agb: ok`。没成功先看编译器格式的错误和 `agb: test failed:`，路径已换回 worktree 里的，完整输出在 `log=`。其他 `agb:` 开头的行自带下一步，照做。
- 要用产物：从 `agb: products=`、`agb: archive=` 给的路径取，下一次产出同类东西的编译会替换它，要长期留的复制出来。cargo 只有 `build`、`rustc` 交产物，只交本项目的库和程序。
- `agb: xcodebuild stopped before building`：前面的 `encountered an error (N)` 只是占位，原因在后面那段原始输出的末尾；要跑准备脚本时在 worktree 里跑。
- 退出码：64 没开始编译，照 `agb:` 那行改；125 同步槽失败，把错误告诉用户，常见原因是子模块本机拿不到；128+N 被信号中断，需要就重跑；其他是 xcodebuild、cargo 自己的。

## 换 worktree 之后

第一次编译会重跑生成步骤，较慢，属正常：上一个 worktree 留下的被 git 忽略的文件（生成代码、venv 等）会被清掉，只留 `ignored_inputs` 声明的和 `keep_generated` 列出的。

- 某个路径重新生成很慢：可以向用户提议列进 `keep_generated`。前提是它的生成步骤自己会核对版本，而且每个读它的编译都会先跑这个步骤；你不替项目断定它安全。
- 出现 `agb: kept N generated paths made by ...`，而且编错涉及这些路径：告诉用户，它的生成步骤可能没核对版本，不该列进去。

## 出错时

| 现象 | 怎么办 |
| --- | --- |
| 找不到 `agb`，行为和这里写的不一样，或出现 `agb: this agb is … but … is at …` | 告诉用户在 agent-build 仓库里跑 `just install` |
| 磁盘不够，或用户问 agb 占了多少 | `agb slots` 列出每个槽；删哪些由用户定，定了用 `agb slots remove <槽>...`，不直接删目录 |
| 想知道谁在编译、有几次在等 | `agb builds`；程序要读时加 `--json`，每个编译一行，没有编译时不输出，读不了时退出码 1 |
| 排队的程序想知道一条编译会占哪个槽 | `agb slots for <xcodebuild 或 cargo 命令>` 只输出槽名，不占槽的不输出；不编译 |

## 给工程提速

Xcode 工程编译慢、输出里有 `agb: phases`、`top misses`、`uncached Swift`、`rewritten by the build` 行，或不用 agb 编译又要多个 worktree 共享编译结果时，读 [speed.md](references/speed.md)。
