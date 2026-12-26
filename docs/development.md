# 开发与复验

在 Windows x64 源码根目录运行 PowerShell。需要 Rust stable、rustfmt、Clippy 和 MSVC + Windows SDK 或 GNU + MinGW binutils。构建脚本使用锁文件，临时文件和产物都在 `tmp`，存在项目便携 GNU 工具链时优先使用；不更改永久环境变量。`tmp` 不随发行包分发。不要在活动 `mods` 目录中构建。

```powershell
.\scripts\build.ps1 -Release -Check -Probe
.\tests\deployment.ps1
.\scripts\check-mod.ps1
```

- `-Check` 包括格式、Clippy 和普通测试。`-Probe` 额外需要桌面、WebView2 和 Windows OpenSSH，使用隐藏窗口和受控回环端点，验证代理、存储隔离、图标、标签共享和生命周期。测试不打开现有站点。
- `deployment.ps1` 在 `tmp/deploy-test` 下生成一次性布局，验证安装、更新、回滚、卸载和保留用户布局。`check-mod.ps1` 需要在运行中的 Herdr App 终端内执行，暂用项目测试 home 检查 GPUI 模块。它不模拟键鼠，不能替代交互验收。
- `-Stress` 只用于 Release。查看 `docs/performance.md` 中的样本口径。

## 获授权的 Linux 测试机

```powershell
$target = 'dev-alias'
.\scripts\build.ps1 -Release -SshTarget $target
.\tests\manager.ps1 -SshTarget $target
```

换成已通过指纹验证且可非交互登录的测试机。需要验证 Core 传输时，请在 Herdr App 终端内运行并确保 Machines 中唯一匹配且已连接。`tests/loopback.py` 只用于显式测试：在 Linux 上经单独 SSH 启动临时回环服务和内存文件，需支持 `memfd_create` 的 Python 3。HTTPS 拒绝测试使用远端 OpenSSL 和本次测试生成的临时自签名证书，不更改信任库。下载测试将附件保存到项目临时目录，核对内容后删除。浏览器夹具在控制管道关闭或 45 秒上限后结束。检查测试输出中的跳过项。管理器测试仅在没有 CLI 转发时运行，使用两个测试身份，不代表两台真实服务器。

`.\scripts\build.ps1 -Release -SshTarget $target -MeasurePreviews` 单独启动 100 张 PNG 的内存文件夹具（240 秒上限）。按序启动隔离的 Release `preview load`，读取实际远端数据、解码并验证缓存文件。计时输出为 `tmp/porthole-b09-*/previews.csv`。附带进程采样时改用 `.\tests\benchmark-cycles.ps1 -PreviewTarget $target`。这些测试不会打开用户的终端或预览窗格。

## 手动交互检查

1. 默认、深色、窄窗口布局确认 Browser 和 Files 同行，单击 Browser，检查新标签标题、主机及再次单击的复用行为。确认本地空间不把远程 URL 当作 Windows 服务。打开空白标签、隧道列表和自检时不创建网页。
2. 用受控开发服务验证 Ctrl+单击、跨端口、登录、失败重试、快捷键焦点、关闭与重开；切换另一台主机同端口，检查站点状态隔离。切换 100%/150%/200% DPI 显示器，检查标题图标、任务栏、地址对比度和标签溢出菜单。
3. 分别在本机和 SSH 终端 Ctrl+单击网页链接，检查各自的浏览器偏好和目标机器。Ctrl+单击远程测试图片、长文本、PDF，检查缩放、换页、取消和复制。修改远端文件后刷新。确认本地文件链接交由 Herdr 处理。
4. 关闭所有页，等待配置的 SSH 回收时间。检查 `scripts/doctor.ps1` 及转发列表。只操作测试专用转发，不关闭其他连接。

## 打包和撤回

```powershell
.\scripts\package.ps1
.\tests\package.ps1 -Archive .\dist\herdr-porthole-0.5.0-alpha.5-windows-x64.zip -CheckMod
```

打包脚本运行 Release 检查，输出 `dist` ZIP 和摘要。GNU 包包含校验过的 `WebView2Loader.dll`，不包含 Runtime。包内有 `SHA256SUMS.txt`、依赖清单、授权文件和用户脚本；不分发个人 `sheet-tabs` 副本、Python 测试夹具、开发工具或用户配置。安装前在新目录解压并核对摘要。`-SkipBuild` 仅供刚验证过本次 Release 构建的开发者使用。

每一阶段保留上个通过检查的包与对应源码版本，在测试 home 复验升级和回滚；受管安装的每次更新会备份上一个包。需要退回时使用 README 中的 Rollback，恢复用户旧布局时需保留相应旧 Mod。原生内嵌阶段只有提案，不需要回滚 Herdr 源码。旧版验证留在 `phase1-validation.md`，不代表当前构建。
