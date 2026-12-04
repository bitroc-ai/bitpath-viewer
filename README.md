# BitPath Viewer

BitPath Viewer 是在 macOS 和 Windows 上只读浏览本地全片切片、灰阶 DICOM、JPEG、PNG 与静态 WebP 的 Rust 桌面应用。影像读取、调窗和渲染均在本机执行。

| 操作 | 使用方式 |
| --- | --- |
| 打开影像 | 点击「打开文件」，或者把文件拖进窗口 |
| 原始大小 | 点击「原始大小」回到 100%。WSI 按第 0 层像素，DICOM 按当前帧横向像素，纵向保留像素间距比例 |
| 关闭影像 | 点击「关闭」返回空画布。加载中也可以关闭 |
| 打开 DICOM 检查 | 点击「打开文件夹」，或者拖入检查目录。在右侧选择检查下的序列、时相或回波 |
| 平移、缩放、适应窗口 | 左键拖动。WSI 用滚轮缩放，DICOM 用 Shift 加滚轮缩放。也可以使用工具栏的缩放按钮。双击画布或按 F 适应窗口 |
| DICOM 翻层 | 在画布上滚动，或按 Page Up / Page Down |
| DICOM 调窗 | 用右键在画布上拖动，或在「灰阶显示」中选择预设、调整窗宽窗位与反相 |
| WSI 全景导航 | 右侧全景图中的黄框表示主画布可见区域。点击定位，拖框平移，缩放比例保持不变。当前层级从 L0（最高分辨率）开始，加载过渡时箭头指向目标层级 |
| WSI 关联图 | 在右侧信息面板选择标签、宏观图或缩略图 |

## v0.2.0 图片与 mask

打开或拖入 JPG/JPEG、PNG、WebP 后，可以滚轮缩放、拖动平移、双击适应窗口，悬停查看像素坐标和值。普通图片单文件上限为 16,777,216 像素。

右侧信息面板显示文件名、大小和原始尺寸。PNG 显示原始像素类型和位深，灰度或索引图还显示原始值范围和不同值数量。文件含有可读 EXIF 时，列出拍摄时间、设备、方向等已有字段。

普通图片在画布只能显示局部时，右侧自动显示全景导航和缩放比例。点击全景图或拖动黄色视野框可以平移；全图可见时导航自动隐藏。PNG mask 的导航沿用主画布的配色和实例高亮。

PNG 默认按原图显示。在右侧选择二值、类别或实例模式。二值模式突出非零像素，类别模式显示颜色图例，实例模式支持点击高亮。灰度或索引 PNG 以原始样本值作为 ID。对于 Aura RGB 实例图，选择「实例 mask」并勾选 Aura RGB，以 R × 256 + G 读取实例 ID，以 B 读取类别。

## 本地构建

安装 Rust stable、C/C++ 工具链和 CMake。开发环境要读取 OpenSlide 格式时，macOS 可安装 Homebrew 的 OpenSlide 4，Windows 则把上游 x64 `libopenslide-1.dll` 放到开发可执行文件同目录。打包脚本会自行配齐运行时依赖。

```sh
cargo run --locked
cargo test --locked
cargo run --locked -- --inspect /path/to/image-or-study
```

## 离线安装包

- macOS 使用 Bash 执行 `scripts/package-macos.sh`。需要 Python 3 和 Xcode 命令行工具，按构建机器架构生成 `.app` 和 `.dmg`。默认使用临时签名。提供 `BITPATH_CODESIGN_IDENTITY` 可改用指定的签名证书。
- Windows x64 使用 PowerShell 7 执行 `scripts/package-windows.ps1`。需要 Visual Studio C++ Build Tools、Windows SDK、Python 3 和 NSIS。可用 `-MakeNsis` 指定 NSIS 路径。安装包按当前用户安装。
- 在 macOS 或 Linux 上交叉构建 Windows x64 安装包时，可使用 LLVM-MinGW UCRT、Ninja 和 NSIS。将 `BITPATH_LLVM_MINGW` 指向解压后的工具链，安装 Rust 的 `x86_64-pc-windows-gnu` 目标后运行 `scripts/package-windows-cross.sh`。
- 产物位于 `dist/`。构建时下载固定版本的 OpenSlide 并核对 SHA-256。运行时可断网。依赖许可和对应源码归档随包提供。双平台 CI 配置为从最终产物运行像素和层序冒烟检查。

## 范围与验证

- 自 0.1.1 起，对于头部标明 Explicit VR Little Endian、顶层短格式字段的两个 VR 字节被置零的部分 DICOM 导出文件，查看器可在内存中恢复字段并直接读取原始像素。读取前会核对数据元素边界和像素长度。

- WSI 的文件后缀用于选择器提示，实际按内容探测。OpenSlide 负责厂商格式，TIFF 后备读取器按 tile 或 strip 读普通 TIFF 和 BigTIFF，KFB/SXS 根据索引和实际图块编码解码。载入超大单层切片时，先显示有界采样预览，放大后逐块读取原图。
- DICOM 支持单文件和递归检查目录。能读取灰阶 1、8、16 位分配像素。每次保留当前对象和少量相邻解码帧。单对象上限为 384 MiB，单帧上限为 16,777,216 像素。几何不足时在信息面板显示回退排序依据。未知传输语法在可读头部情况下列出原 UID，解码时显示原因。
- 当前实现浏览原始采集平面。真实样本、参考查看器对照和干净系统验收见 [验证记录](docs/验证记录.md)。第三方依赖见 [第三方组件](docs/第三方组件.md)。

## 客户端下载站与 tag 发布

网站源文件在 `web/`。用 `python3 web/build.py` 生成本地预览，打开 `dist/site/index.html` 即可。预览模式显示产品界面与三个平台卡片，发布时才写入下载链接。

首次发布前，在仓库 **Settings → Pages → Build and deployment → Source** 选择 **GitHub Actions**。如果 `github-pages` 环境限制部署来源，请在该环境的部署规则中允许版本 tag `v*`。私有仓库需使用支持私有仓库 Pages 的 GitHub 方案。

选择公开可访问的 Pages 站点。安装包和页面一起发布，访客可以直接下载，仓库源码仍按仓库自身权限访问。站点保留本次发布的三个安装包。

发布采用 `v主版本.次版本.补丁版本`。先提交代码，确保 `Cargo.toml` 和 `Cargo.lock` 中的项目版本已同步，再为该提交创建并推送同版本的新 tag。例如发布 0.2.0 时运行：

```sh
git tag v0.2.0
git push origin v0.2.0
```

Actions 从该 tag 构建 Apple Silicon DMG、Intel Mac DMG 和 Windows x64 EXE，并挂载或安装最终产物做冒烟测试。三个包均通过后，工作流将它们复制到站点的 `downloads/<tag>/` 目录，随后将页面与安装包一起部署。普通分支提交、PR 和手动打包仅执行 CI。失败后可在原 Actions run 中重试失败的任务。
