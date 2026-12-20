# `v0.2.0-nt` 发布与 tag 重打清单（WS16）

> 适用版本：`better-rsui 0.2.0-nt`
> **纪律**：本工作流（WS16）**不执行** `cargo publish`、**不推送** git/tag、**不上传** crates.io。下列 tag 与发布步骤为维护者收口清单；本地 tag 创建也须在集成回主库、门禁通过后由维护者执行。

## 0. 角色与边界

- **WS16 交付**：文档（`docs/competitive.md`、`docs/ENGINE_API.md`、README 双语）、CHANGELOG 收口、打包脚本、本清单、`CHANGES.md`。
- **不在 WS16 执行**：crates.io 发布、GitHub 推送、tag 推送、Release 附件上传。
- **主库只读**：`ui-duel\better-rsui-0.1.0` 不被修改；集成由主 Agent 按各工作流 `CHANGES.md` 合并。

## 1. 发布前门禁（必须全部通过）

### 1.1 版本与变更记录

- [ ] 根 `Cargo.toml` 的 `version = "0.2.0-nt"`；`showcase/Cargo.toml` 版本一致。
- [ ] `CHANGELOG.md` 的 `0.2.0-nt` 条目收口：Added / Changed / Fixed / Not in this release 齐全，数字与 `docs/` 既有实测一致。
- [ ] 未跑出的指标（engine 内核产物体积、跨框架同屏基准）已标注「待 WS13/WS14 实测填入」，**没有**编造跨框架跑分。

### 1.2 构建与测试（engine-only 配置）

```powershell
cd <ws16-docs-release>
$env:CARGO_TARGET_DIR='C:\Users\zhang\Doubao\chats\2026-12-11\new-chat\better-rsui-0.2-workplan\_shared-target'
& 'C:\Users\zhang\.cargo\bin\cargo.exe' build --release --no-default-features --features engine --bin rsui-core
& 'C:\Users\zhang\.cargo\bin\cargo.exe' test  --release --lib     --no-default-features --features engine
```

- [ ] build 成功（release, `--no-default-features --features engine`）。
- [ ] lib 测试全部通过（0 failed）。
- [ ] 未启动可见窗口程序；perf 采集走 `RSUI_CORE_PERF=<frames>` 离屏跑帧。

### 1.3 文档与链接

- [ ] README 中文 / English 两段齐全，引擎 API 概述互相一致。
- [ ] `docs/ENGINE_API.md`、`docs/competitive.md` 内部链接可解析；与 `XML.md` / `XAML.md` / `ARCHITECTURE.md` / `EGUI-VS-BETTER-RSUI.md` / `BENCHMARKS.md` / `COMPARISON.md` 无悬空引用。
- [ ] 源码树无 `target/`、临时日志、截图以外的垃圾残留。

## 2. 构建发布产物

### 2.1 打包脚本

```powershell
pwsh -File scripts/release.ps1
```

产物落在 `<repo>/release/`：

- [ ] `better-rsui-<version>-source.zip` —— 源码树，排除 `target/`、`.git/`、`release/`、日志与构建产物。
- [ ] `showcase-<version>-windows-x64.zip` —— 内置 `showcase.exe` + `assets/` + `pages/` + `ui.xml` + README/Cargo 清单。

### 2.2 产物核对

- [ ] 解压 showcase zip，`showcase.exe` 在有桌面的机器上可启动（人工验收；WS16 不交互点击）。
- [ ] 源码 zip 内不含 `target/` 目录与本机绝对路径缓存。
- [ ] 两个 zip 大小记录到发布说明；engine 内核单文件体积如已实测，补入 `docs/BENCHMARKS.md`，否则保持「待 WS13/WS14 实测填入」。

## 3. Tag 重打清单（本地；推送为独立维护者步骤）

> 以下命令在**集成回主库之后**于主库工作区执行。WS16 不执行任何推送。

### 3.1 首次打标签

```bash
# 在主库根目录
git tag -a v0.2.0-nt -m "better-rsui 0.2.0-nt: self-written engine core, declarative XML/XAML runtime"
git tag -n v0.2.0-nt
git show v0.2.0-nt
```

- [ ] 标签为带注释标签（`-a`），消息含版本号与一句话摘要。
- [ ] `git show v0.2.0-nt` 指向的提交包含本次收口的文档、脚本与 CHANGELOG。

### 3.2 重打已存在的本地标签

若本地已有旧的 `v0.2.0-nt`：

```bash
git tag -d v0.2.0-nt          # 删除旧本地标签
git tag -a v0.2.0-nt -m "..." # 重新创建
```

- [ ] **不使用** `git push --force` 覆盖远端标签；远端标签推送须单独评审。
- [ ] 重打后核对标签指向提交与 `CHANGELOG.md` 一致。

### 3.3 推送（WS16 不执行）

```bash
# 维护者显式确认后才执行：
git push origin v0.2.0-nt
```

- [ ] 本次发布**不**执行本条；WS16 结束时本地标签状态以 `CHANGES.md` 记录为准。

## 4. crates.io 发布（WS16 明确不执行）

> 以下为维护者步骤，**不在 WS16 工作流内运行**。

1. 预检（不上传）：

   ```bash
   cargo publish --dry-run --no-default-features --features engine
   ```

2. 核对 `Cargo.toml`：`description` / `homepage` / `documentation` / `repository` / `keywords` / `categories` / license 齐全；`showcase` 包 `publish = false` 不参与发布。
3. 评审通过后由维护者执行 `cargo publish`；发布后**不要**重打同一版本号的标签——crates.io 版本不可覆盖。
4. 发布完成后在 GitHub Release 附件挂载第 2 节的两个 zip。

## 5. 回滚与异常处理

- **本地标签打错**：`git tag -d v0.2.0-nt` 后按 3.2 重建；未推送前不影响远端。
- **Release 草稿有误**：删除草稿 Release，修正后重新生成附件；不要删除已发布的 crates.io 版本。
- **打包脚本失败**：先修脚本与门禁，再重跑；不要手工把 `target/` 产物塞进源码 zip。

## 6. 完成判定

- [ ] 第 1 节门禁全部勾选。
- [ ] 第 2 节两个 zip 已生成并核对。
- [ ] `CHANGES.md` 记录：任务勾选、文件清单、接口契约、验证命令与实测输出、已知问题。
- [ ] WS16 未产生任何 `cargo publish` / `git push` / tag 推送动作。
