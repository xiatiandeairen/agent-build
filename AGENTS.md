# agent-build

`agb` 让任意 worktree 里的 `xcodebuild` 和 `cargo` 都在每个项目固定的一个构建槽里编译，增量编译和编译缓存在 worktree 之间延续。权威文档：[docs/design.md](docs/design.md)（目标、职责边界、取舍、依据、局限；只写意图，实现以代码为准）、[docs/cases.md](docs/cases.md)（行为清单）、[skill/SKILL.md](skill/SKILL.md)（给外部 agent 的用法）；介绍和安装见 [README.md](README.md)。

## 完成标准

`just check` 全绿才算完成。交付前另跑 `aq run -- just smoke`（对 `tests/fixtures` 真实跑 xcodebuild，要几分钟，经 aq 借一台 iOS 模拟器）。

## 硬约束

- 测试以外不用 `unwrap`/`expect`/`panic`，函数不超过 60 行（由 `Cargo.toml`、`clippy.toml` 里的 clippy lint 兜底，`just clippy` 执行）；每个 `.rs` 文件不超过 400 行（由 `scripts/check-size.sh` 兜底）。
- 依赖只用 workspace 内的路径依赖，`agent-build-core` 不依赖任何包（由 `scripts/check-deps.py` 兜底）。
- `agent-build-core` 只放纯逻辑，不碰 git、Xcode 和文件系统，外部操作放进 `agent-build-sys`（core 的依赖为空由 `scripts/check-deps.py` 兜底；core 里做 IO 无检查）。
- 新增或改变对外行为，先在 `docs/cases.md` 加一行；守它的测试在 `#[test]` 正上方的注释里写编号（`// A3, A3.1`）；`tests/` 下不守任何用例的测试写 `// outside the table: <原因>`（由 `scripts/check-cases.py` 兜底）。
- 命令、输出或退出码变了，同一个提交里改 `skill/SKILL.md`（无检查）。
- 文档、用例和测试里提到雇主的代码库，只用中性占位（`某企业 iOS 工程`、`my-app`）（无检查）。

## 先问人

- 改项目文件 `.agents/agent-build/config.yaml` 的键或含义：各项目把它提交在自己的仓库里。
- 改构建槽的存储结构（槽目录下放什么、放在哪）：升级后每个已有的槽、每个容器都要冷编一次，见 design.md §3.8、D11。

## 做什么读什么

| 任务 | 读 |
| --- | --- |
| 判断一个问题该不该 agb 修，或在两种做法之间选 | design.md §1.2 范围（职责边界的唯一出处）、§2 设计取舍 |
| 改某个机制，或想知道某条规则为什么这样定 | design.md §1.4 不变量、§2 的决策表、§3 机制的依据 |
| 改 `agb cargo` | design.md §3.7 cargo |
| 加或改用例 | docs/cases.md |
| 改命令、输出或退出码 | skill/SKILL.md |
| 给项目提编译提速建议 | skill/speed.md |
| 把当前检出装到本机 | `just install` |

## 坑

- 改了 `src/`、`crates/` 或 `skill/` 后：agent 用的仍是已安装的 `agb` 和已安装的 skill，直到 `just install` 从同一个提交把两者一起装上；`agb --version` 会写出它编自哪个提交。
