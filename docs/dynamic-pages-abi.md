# 动态页面热加载 · 自定义页面接口约定（v0.2 / WS10）

本文约定自研内核（`engine`）运行时动态页面的两层接口：

1. **宿主 API**（Rust 侧）：`EngineApp` / `DynamicPages` 如何注册、卸载、重载页面。
2. **页面描述符 ABI**（原生共享库侧）：第三方或后台编译产物导出的 cdylib 必须满足的二进制约定。

## 1. 生命周期（解释执行 → 后台编译 → 热替换）

```
dynamic_page(name, xml, dir)
   │
   ├─ 立即：XML 解释解析为 Document，挂进渲染表，UI 不等编译即可显示/交互
   │
   └─ 后台线程：rustc --edition=2024 --crate-type=cdylib -C opt-level=s
                 把同一份 XML 编成携带页面快照的 cdylib
          │
          每帧 poll() 收回后台结果：
          ├─ 成功：加载库 → 解码快照 → 热替换渲染表中的 Document（进程不重启）
          └─ 失败：保留解释版本，写入 toast（2.6s），页面继续可用
```

- 解析期（XML 语法/校验）错误在注册时同步返回，不启动后台线程。
- 编译期/链接期/加载期失败都走「保留解释版本 + toast」路径，不会把当前页面拉垮。
- 同一页面多次 `reload_page` 会取消上一轮未完成的编译登记（旧后台线程结束后其结果被丢弃）。

## 2. 宿主 API（`better_rsui::engine::app::EngineApp`）

| 签名 | 说明 |
| --- | --- |
| `dynamic_page(&mut self, name: &str, xml: &str, dir: &str) -> Result<(), String>` | 注册运行时页面；解释版本立即上线，后台编译成功后热替换。`dir` 为生成源码/产物目录，空串取 OS 临时目录下 `brs-dynamic/<tag>/`。XML 校验错误以 `Err(String)` 返回。 |
| `remove_page(&mut self, name: &str) -> bool` | 卸载页面并丢弃其待决编译；若当前可见页被删，自动切到首个剩余页面。返回是否曾存在。进程不重启。 |
| `reload_page(&mut self, name: &str, xml: &str, dir: &str) -> Result<(), String>` | 重新解析 XML 并重启后台编译，替换线上 Document；可用于已存在或新页面。 |

状态查询（`better_rsui::engine::dynamic::DynamicPages`，由 `EngineApp` 内部持有）：

| 接口 | 说明 |
| --- | --- |
| `origin(name) -> Option<PageOrigin>` | `Interpreted`（解释版本）/ `Compiled`（已热替换为编译快照）。 |
| `status(name) -> Option<CompileStatus>` | `Pending` / `Ready` / `Failed(String)`。 |
| `compiled_path(name) -> Option<&Path>` | 已安装编译产物的库文件路径。 |
| `contains(name) -> bool` | 是否已注册。 |

### 枚举契约

```rust
pub enum PageOrigin { Interpreted, Compiled }

pub enum CompileStatus {
    Pending,                                  // 已解析，后台编译未回报
    Ready,                                    // 编译成功，快照已安装
    Failed(String),                           // 编译/加载失败，message 为错误详情
}
```

### 环境变量 / 外部命令

| 项 | 约定 |
| --- | --- |
| `RUSTC` | 覆盖编译用的 rustc 可执行文件；未设置时用 PATH 中的 `rustc`。后台线程经 `std::process::Command` 调用。 |
| 编译参数 | `--edition=2024 --crate-type=cdylib -C opt-level=s -o <out_dir>/<tag><dll_suffix> <out_dir>/<tag>.rs`。 |
| 产物目录 | `dir` 为空时：`std::env::temp_dir()/brs-dynamic/<sanitized-name>/`；否则 `dir/<sanitized-name>/`。标签中非 `[A-Za-z0-9_.-]` 字符替换为 `_`。 |
| 产物文件名 | 每次编译世代使用唯一标签 `<tag>_<counter>_<micros>`，避免覆盖已被进程锁定的旧 cdylib（Windows 下加载中的 DLL 不可写）。 |

## 3. 页面描述符 ABI（cdylib 侧）

### 3.1 导出符号

自定义页面库必须导出一个 C ABI 函数：

```c
// 函数名：better_rsui_page
// len: 宿主传入的有效可写指针；函数写入快照字节长度
// 返回：指向静态字节数组的只读指针；空指针表示失败
const unsigned char* better_rsui_page(usize* len);
```

Rust 等价签名（由 `dynamic::cdylib_source` 生成）：

```rust
#[unsafe(no_mangle)]
pub unsafe extern "C" fn better_rsui_page(len: *mut usize) -> *const u8 {
    unsafe { *len = DATA.len(); }
    DATA.as_ptr()
}
```

约定：

- **零依赖**：库不链接 better-rsui 运行时，只含一个 `static DATA: &[u8]`；符号在库存活期间有效。
- **调用语义**：函数不分配、不移动 `DATA`；指针在库被卸载前一直有效。宿主在库保持加载的期间内读取快照字节。
- **平台**：Windows 经 `LoadLibraryW` + `GetProcAddress` 加载；`better_rsui_page` 符号名必须精确匹配（C 标识，无修饰后缀）。
- 找不到符号、返回空指针、长度与内容不一致，宿主记为 `Failed` 并保留解释版本。

### 3.2 快照二进制格式（`BRSP` v1）

字节序：小端；字符串为 `u32 LE 长度 + UTF-8 字节`；映射为 `u32 计数 + (key, value)…`。

| 偏移 | 内容 |
| --- | --- |
| 0..4 | 魔数 `b"BRSP"` |
| 4..8 | 格式版本 `u32 LE = 1`（`FORMAT_VERSION`） |
| 8.. | 根节点 `Node`（递归） |
| 之后 | 样式表规则序列：选择器字符串、伪类字符串（`""`/`hover`/`focus`/`disabled`）、属性映射、行号 |
| 之后 | 警告字符串序列 |
| 之后 | `source_name` 字符串 |
| 之后 | `base_dir` 标记（`1` + 路径字符串；`0` 表示无） |

`Node` 编码顺序：标签名（`NodeKind::name()`）、行号 `u32`、文本、属性映射、子节点计数 `u32`、子节点递归。

编解码由 `better_rsui::dynamic::{encode, decode}` 提供；手写库应直接承载 `encode(document)` 的输出，不要自行改写字节布局。

### 3.3 生成路径（内置编译器）

`dynamic::compile_to_library(xml, source_name, out_dir, tag)`：

1. `Document::parse_named` 校验 XML；
2. `encode` 生成快照字节；
3. `cdylib_source` 产出仅含静态字节数组与导出函数的 Rust 源码；
4. `rustc` 编成 cdylib 返回库路径。

### 3.4 兼容与升级

- 版本不匹配、魔数错误、截断/非法 UTF-8 均由 `decode` 返回校验错误，宿主转 `Failed`。
- 未来格式升级必须递增 `FORMAT_VERSION`；宿主拒绝低/高版本并保留解释版本，不做静默降级。
- 快照只承载页面结构与样式；交互状态（`vars`、鼠标、toast、导航）始终由宿主 `UiState` 持有，不进库。

## 4. 验证方式（离屏，不弹窗）

- 单元测试直接构造 `DynamicPages`，用临时目录与可用 `rustc`（或 `RUSTC` 覆盖）跑通：解释版本上线 → 后台编译 → 快照热替换；非法 XML 注册即拒；编译失败保留解释版本并写 toast；`remove` 后 `reload` 换新文档。
- 不创建 `Window`/`Gpu`；宿主接线（`dynamic_page/remove_page/reload_page` 与每帧 `poll`）由 `EngineApp` 在真实帧循环中调用，行为与上述单测路径一致。
