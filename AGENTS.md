# agent-build

`agb` 让任意 worktree 里的 `xcodebuild` 和 `cargo` 都在每个项目固定的一个构建槽里编译，增量编译和编译缓存在 worktree 之间延续。

## 职责范围

agb 只负责让一次编译在槽里跑得快且结果对，并把结果交回调用方的 worktree。范围内的错是 agb 的 bug；范围外的只保证不掩盖，在输出里点名缺什么，不替调用方做。

- 负责：
  - 槽里的代码和调用方 worktree 一致，同一个槽同一时刻只被一个编译写
  - 复用 DerivedData、编译缓存和 cargo 的 target 目录
  - 产物、结果包、归档、日志交到调用方自己的 worktree
  - 把错误、失败的测试和没满足的前提整理成照着做就行的几行
  - 不编译的 `xcodebuild`、`cargo` 调用原样放行
- 不负责：
  - 编译前的准备（生成代码、下载 SDK、打 xcframework）和修工程：归工程
  - 增量判断和缓存 key 的对错：归 Xcode 和 Cargo，不重试、不清理，保留完整日志
  - 排队、机器同时跑几个编译：归 aq 和 CI 配置
  - 拉依赖、磁盘空间：归环境，原样输出，不自动删槽
  - 初始化子模块：归调用方，原样镜像，不联网

## 完成标准

`just check` 全绿才算完成。交付前另跑 `aq run -- just smoke`（对 `tests/fixtures` 真实跑 xcodebuild，要几分钟，经 aq 借一台 iOS 模拟器）。

## 硬约束

- 测试以外不用 `unwrap`/`expect`/`panic`，函数不超过 60 行（由 `Cargo.toml`、`clippy.toml` 里的 clippy lint 兜底，`just clippy` 执行）；每个 `.rs` 文件不超过 400 行（由 `scripts/check-size.sh` 兜底）。
- 依赖只用 workspace 内的路径依赖，`agent-build-core` 不依赖任何包（由 `scripts/check-deps.py` 兜底）。
- `agent-build-core` 只放纯逻辑，不碰 git、Xcode 和文件系统，外部操作放进 `agent-build-sys`（core 的依赖为空由 `scripts/check-deps.py` 兜底；core 里做 IO 无检查）。
- 新增或改变对外行为，先登记用例，守它的测试在 `#[test]` 正上方的注释里写编号（`// A3, A3.1`）；`tests/` 下不守任何用例的测试写 `// outside the table: <原因>`（由 `scripts/check-cases.py` 兜底，登记的位置和格式见它开头的说明）。
- 复用只交给 Xcode 和 Cargo 自己的输入追踪：不加自动重编、自建内容清单、rustc wrapper（无检查）。
- 只写调用方 worktree 里 agb 的输出目录，不改它的其他文件和 git 状态（无检查）。
- 命令、输出或退出码变了，同一个提交里改 `skill/SKILL.md`，并在提交正文写一行 `BREAKING CHANGE: <调用方要改什么>`；破坏性变更只能进次版本号（版本规则见 RELEASING.md，由 `scripts/release.sh` 和用例 A38 兜底；漏写这一行无检查）。
- 文档、用例和测试里提到雇主的代码库，只用中性占位（`某企业 iOS 工程`、`my-app`）（无检查）。

## 先问人

- 改项目文件 `.agents/agb/config.yaml` 的键或含义：各项目把它提交在自己的仓库里。
- 改构建槽的存储结构（槽目录下放什么、放在哪）：升级后每个已有的槽、每个容器都要冷编一次。

## 做什么读什么

| 任务 | 读 |
| --- | --- |
| 改命令、输出或退出码 | skill/SKILL.md |
| 给项目提编译提速建议 | skill/references/speed.md |
| 把当前检出装到本机 | `just install` |
| 发版（只在用户说发版时） | RELEASING.md；`just release [minor]` 先预览，用户确认后加 `--yes` |

## 坑

- 改了 `src/` 或 `crates/` 后：agent 用的仍是已安装的 `agb`，直到 `just install`；`agb --version` 会写出它编自哪个提交。`skill/` 由 `~/.claude/skills/agent-build` 直接链接，主检出里一改新会话就读到，可能比已安装的 `agb` 新：改了命令或输出的提交合入主检出后，接着跑 `just install`。
