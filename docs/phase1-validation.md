# Phase 1 历史验证记录（非当前版本）

2026-12-13，Windows 11 专业版 x64 Build 26300，i7-12800HX，系统可见内存约 31.7 GiB，Intel UHD / RTX 4070 Laptop。WebView2 `158.0.4370.61`，OpenSSH for Windows `9.5p2`，Rust `1.100.1`，GNU x64 Release。Herdr App `0.1.21` / Core `0.1.23`。

## Phase 1A 本地验证

运行 `.\scripts\build.ps1 -Release -Check -Probe`。6 项普通测试与 2 项 Windows 集成测试通过。`.\scripts\check-mod.ps1` 在隔离目录通过；Herdr 的 `check` 不执行真实的 `handleLink` 点击逻辑。

| 项目 | 观察结果 |
|---|---|
| URL 与目标解析 | IPv4、IPv6、别名、用户及端口、转义、空查询与片段、国际化域名和非法输入用例通过 |
| 监听归属与互斥 | 识别本测试进程的回环监听；拒绝重复占用相同目标，释放后可再申请 |
| 真实 WebView2 + 本地模拟 SOCKS | A、B 两个顺序创建的临时会话，各验证 localhost、127.0.0.1、[::1]、internal.example.test，均由对应模拟端点返回内容 |
| 存储与 URL | 页面检查初始 Cookie 和 LocalStorage 为空、写入后可读、Fragment 正确。第二个会话未读到第一个会话的数据 |
| 代理退出 | 两次断开模拟端点后 HTTP 导航均失败；对应端口的本地 IPv4/IPv6 监听器均未收到直连 |
| SSH 回收 | 自建 OpenSSH 客户端在等待本地握手时，释放专属 Job 后在 3 秒断言期限内退出。未建立真实 SSH 隧道 |
| 关闭到回收 | 一次 Release 运行中，两个样本约 1.131 秒、0.816 秒 |

关闭计时从测试投递 `WM_CLOSE` 前到收到 `BrowserProcessExited`、释放环境并完成临时目录删除后结束。样本是隐藏测试窗口，在模拟代理断开后关闭，不包含真实 SSH 连接回收，不代表常规使用分位数。测试后未观察到仍运行的 `porthole.exe` 或匹配本次测试数据目录的 WebView2 进程。

## Phase 1A 真实 SSH 验证

2026-12-13，同一台 Windows 机器，运行 `.\scripts\build.ps1 -Release -Check -SshTarget '<测试目标>'`。Herdr Machines 中确认存在唯一对应的已连接 SSH 目标。Windows OpenSSH 非交互登录并严格验证主机身份，真实 `Route::connect` 创建动态转发，隐藏的 WebView2 通过该路由访问远端 Linux 的临时 HTTP 页面。

- `localhost`、`127.0.0.1` 和 `[::1]` 三次导航均通过。服务端只接受带本次随机标记和指定查询参数的路径，页面通过脚本核对 Fragment 和主机名。
- 收到 `BrowserProcessExited`，临时浏览目录已清理。释放专属 Job 后，受管 `ssh.exe` 在 3 秒断言期限内退出。关闭控制管道后远端测试服务正常退出。
- 这次单项集成测试总耗时 2.01 秒，包含临时服务启动、建连、导航和回收，**不是首次打开网页的耗时**。该测试没有执行真实的 Herdr Ctrl+点击。

## Phase 1B 复验

2026-12-13，同机 Release 构建。`scripts/build.ps1 -Release -Check -Probe -SshTarget '<测试目标>'` 的格式检查、Clippy、7 项普通测试、2 项本机集成测试及 1 项真实 SSH 集成测试均通过。后续微调命名管道身份键和工具栏着色后又复跑了本机套件。

- 隐藏窗口验证了地址栏 Enter 导航与 WebView2 地址同步、代理断线及退出。命名管道单测验证同目标二次投递、目标和路由分隔、销毁后不可用。
- Linux 实测 WebView2 经 SSH 动态转发访问三类回环地址，并通过 `-L` 的 IPv4/IPv6 本地监听器读取同一远程标记。没有启动用户的系统默认浏览器。
- 3 项图片测试覆盖四种格式、内容缓存复用、模拟超过 8 MiB 的多块读取、损坏与元数据变化拒绝、URI 输入。另通过 `hc exec` 读取 Linux 内存文件中的测试 PNG，验证了相对路径、传输摘要和本地解码。
- Herdr `check` 通过。模拟 JS 入口验证本地与公网链接放行、拒绝自定义连接、缺 Runtime 提示、原始窗格/目录和新标签回退。未将此视为真实点击测试。
- 临时目录通过安装、重复安装拒绝、更新、回滚、卸载及保留已编辑布局。使用实际个人布局的副本验证了除链接处理器外 JSON 数据一致。没有启用正式安装。

## 尚未验收

未测试实际 Ctrl+点击、跳板机、非回环域名的远端 DNS、两台真实主机并发同端口、断网恢复、WebSocket、SSE、Vite HMR、HTTPS、下载、Herdr 强制退出或多显示器。测试不是所有网络请求均无本地回退的证明。

未测正式性能场景：原版 Herdr、插件未使用、1/10 个 SSH 会话、5 个转发、单页、同主机三页、不同主机三页、30 次开关、100 张图片、全部关闭、最小化、网络断开恢复、长时间空闲。

Private Working Set、Working Set、Private Bytes、CPU、GPU 及显存、线程、句柄、进程总量、冷启动和首次导航时间均未做正式基准。不能由本次功能验证推断已达到 5/10/15 MiB 或 0.1% CPU 目标。正式测试应使用同版本基线、真实进程归属和多次采样，单列 Herdr、Rust、SSH、WebView2 数据及合计，不能累加整机同名进程。
