# BitPath Viewer

[English](README.md) · **简体中文**

BitPath Viewer 是一款适用于 macOS 和 Windows 的只读桌面影像查看器，支持全视野数字病理切片（WSI）、灰阶 DICOM 检查和常见图片。文件在本机解码和渲染，安装后可离线使用。

![BitPath Viewer 简体中文夜间界面，Aperio 切片上显示 250 μm 参考网格，右侧显示全片导航和信息面板](web/viewer.webp)

## 浏览影像

[鼠标与触控板交互设计规范](docs/mouse-interaction.md)涵盖画布、序列、导航及浮动控件。

从 **打开** 菜单选择影像文件或 DICOM 检查目录，也可以直接拖到画布上。菜单中可以重新打开最近浏览过的影像。右上角可显示或隐藏 **信息面板**（快捷键 **I**），也可切换界面语言和日间／夜间模式。

| 输入 | 操作 |
| --- | --- |
| 全视野切片 | 打开切片入口文件。MRXS、VMS 和 VMU 的配套文件需保留在原相对路径。滚轮缩放，拖动平移。在可折叠的 **全片导航** 中点击可跳到对应区域，拖动视野框可平移。查看器按需加载视野内的图块。 |
| 灰阶 DICOM | 打开单个文件，或打开目录以递归扫描整套检查。在信息面板中选择序列、时相或回波。多层序列默认滚轮翻层，按住 Shift 滚动可缩放；状态栏可交换这两种动作，按住右键拖动可调节窗宽和窗位。默认显示原始采集平面。 |
| JPEG、PNG 或静态 WebP | 将光标停在图像上可查看像素坐标和值。PNG 掩膜支持二值、类别和实例模式。灰度图和索引图保留原始样本值作为 ID。Aura RGB 实例模式用 `R * 256 + G` 计算实例 ID，用 `B` 表示类别。 |

含参考图的混合 DICOM 序列会在信息面板中分组。打开序列后默认浏览断层切片，点击「参考图」可单独查看、平移和缩放。支持 8 位 RGB 参考图；参考图不参与三平面、三维和空间对照。

浏览切片、普通图片或 DICOM 原片时，点击浮动缩放栏中的 **适应**、双击画布或按 **F** 可使图像适应窗口。点击缩放栏中的 **1:1** 可按原图像素显示。单帧 DICOM 的上限为 16,777,216 像素，单个 DICOM 对象的上限为 384 MiB。

**大图浏览**　JPEG、PNG 和 WebP 超过 16,777,216 像素时先显示预览。放大、悬停取色或切换掩膜模式时，程序按需读取原图。内存中的原图最多支持 67,108,864 像素，解码样本上限为 256 MiB。

更大的非交错 8 位 RGB 或 RGBA PNG 可通过临时文件查看原图细节和像素值，最多支持 268,435,456 像素。临时文件最多占用 1 GiB，切换或关闭图片后释放。掩膜需要内存中的原图。状态栏显示 **仅预览** 时，无法使用 1:1、精确取色或掩膜。各格式的限制见[兼容性记录（英文）](docs/compatibility.md#large-images)。

### CT 和 MR 阅片

![BitPath Viewer 简体中文界面中的四种胸部 CT 视图。左上为轴位原片，右上为轴位、冠状位和矢状位三平面重建，左下为同一层面的肺窗与软组织窗对照，右下为胸廓三维重建。](assets/ct-views-zh-CN.webp)

四种视图均取自胸部 CT 病例 LIDC-IDRI-0001。对照视图并排显示 133 层中的第 83 层，左侧为肺窗，右侧为软组织窗。[下载此 DICOM 序列](https://services.cancerimagingarchive.net/nbia-api/services/v1/getImage?SeriesInstanceUID=1.3.6.1.4.1.14519.5.2.1.6279.6001.179049373636438705059720603192)

CT 影像来自 S. G. Armato III 等人于 2015 年在 The Cancer Imaging Archive 发布的 *Data From LIDC-IDRI*。[数据集 DOI](https://doi.org/10.7937/K9/TCIA.2015.LO9QL9SX) · [CC BY 3.0 许可](https://creativecommons.org/licenses/by/3.0/)

打开检查目录，选中序列。原片、三平面和对照中的可翻层视图在底部状态栏提供单步、正反向播放和循环。默认每秒 12 帧，可调至 1–60 帧；三平面和对照中的播放控件作用于当前活动视窗；在 **原片** 视图下，多时相序列可开启「固定位置播放时相」。

通过顶部工具栏分段按钮（或快捷键 **1**–**4**、**Esc** 返回原片）在 **原片**、**三平面**、**对照** 和 **三维** 间切换，右侧信息面板（**I**）同步提供序列切换、灰阶窗与各视图参数。

| 视图 | 操作 |
| --- | --- |
| 三平面 | 点击或拖动十字线定位同一患者坐标。默认滚轮沿切面法向浏览，Shift＋滚轮缩放，中键拖动平移，右键拖动调窗。可在侧栏旋转斜切面，或在工具条选择 MIP、MinIP、平均投影及毫米层厚。 |
| 对照 | 检查中至少有两幅影像时可用。支持双窗、三窗、四窗切换，点击视窗左上角标签或右侧栏为各窗选择序列。空间联动根据参考坐标系、方向和各张原片的实际位置匹配，薄层序列的多层可能对应厚层序列的同一层。可独立开关位置、缩放、平移和窗宽窗位。 |
| 三维 | 在表面和体渲染间切换。拖动旋转，滚轮缩放，在右侧栏调节阈值（含预设）、裁切比例或体渲染不透明度。点击可见结构返回三平面定位。MR 阈值使用当前序列的信号尺度。 |

选择 **距离**（**D**）或 **椭圆 ROI**（**E**）后在切面上拖动，可读取毫米距离、区域面积及平均信号值。带时相标识的序列可在主视图生成同一 ROI 的时相曲线，曲线显示在右侧栏中。横轴优先采用有效采集时间，其他情况按时相编号。曲线按患者坐标采样，患者运动会影响对应位置。切回 **原片** 会定位到主视图当前点附近的原始切层。

从原片进入三平面或三维时，优先使用当前序列。若其空间信息不满足重建要求，程序会在同一次检查中选择帧数最多的可重建层栈。整次检查都没有合适层栈时，这两个入口置灰。在重建视图内手动选择不规则层栈，会显示原始切面及无法重建的原因。体数据在进入阅片区后按序列读取，单卷解码预算 768 MiB，同时受本机 GPU 三维纹理尺寸限制。

### WSI 参考网格

打开 WSI 主切片后，点击浮动缩放栏中的网格图标或按 **G** 可开关网格。点击图标旁的间距值可选择每格大小，选定后会自动开启网格。

| 切片像素间距 | 可选网格间距 |
| --- | --- |
| 已标定 | 100 μm、250 μm、500 μm（默认）或 1 mm |
| 未标定 | 128 px、256 px、512 px（默认）或 1024 px，按原图像素计算 |

将光标移到切片上可查看当前格的行号和列号。行列从切片左上角开始，均从 1 计数。同一组织位置的行列号在平移或缩放时保持不变。缩小浏览时，界面会减少绘制的网格线，并提示每隔几格绘制一条线。

## 从源码运行

安装稳定版 Rust、CMake 和 C++ 工具链。macOS 使用 Xcode 命令行工具，Windows 使用 Visual Studio C++ 生成工具和 Windows SDK。在仓库根目录运行以下命令，用项目自带的 PNG 检查开发环境：

```sh
cargo run --locked -- assets/bitpath.png
```

运行 `cargo run --locked` 可打开空窗口。也可以在命令行调用同一套读取器，直接查看文件信息和像素值：

```sh
cargo run --locked -- --inspect assets/bitpath.png
```

读取依赖 OpenSlide 的厂商切片时，开发环境需要 OpenSlide 4。macOS 可运行 `brew install openslide`。Windows 将 OpenSlide x64 运行库（含 `libopenslide-1.dll`）复制到 `target/debug/` 下，与可执行文件放在一起。发布的安装包已包含运行库。

## 代码入口

可以从 [src/source.rs](src/source.rs) 开始读。桌面界面和 `--inspect` 共用这个入口。传入目录时，程序扫描 DICOM 检查；传入文件时，依次尝试切片、普通图片和 DICOM 读取器。

| 要修改的功能 | 对应代码 |
| --- | --- |
| 切片读取、金字塔层级、图块 | [src/wsi/](src/wsi/) 包含 OpenSlide、TIFF/BigTIFF 和 KFB/SXS 读取器 |
| DICOM 检查分组、切片顺序、像素解码 | [src/dicom/](src/dicom/) 负责检查目录、帧的空间几何信息和灰阶解码 |
| PNG 掩膜、像素采样值、图片元数据 | [src/raster.rs](src/raster.rs) 和 [src/raster/metadata.rs](src/raster/metadata.rs) |
| 大图预览、高清瓦片和临时文件 | [load.rs](src/raster/load.rs)、[canvas.rs](src/raster/canvas.rs) 和 [bands.rs](src/raster/bands.rs) |
| 界面控件和导航 | [src/app.rs](src/app.rs) 处理 egui 界面，[src/theme.rs](src/theme.rs) 定义主题和控件，[src/navigator.rs](src/navigator.rs) 处理全片导航 |
| 三平面、序列对照、三维和连续播放 | [src/workstation/](src/workstation/) |
| WSI 网格和渲染 | [src/grid.rs](src/grid.rs) 实现参考网格，[src/render.rs](src/render.rs) 管理视口和渲染 |

## 测试与打包

```sh
cargo fmt --check
cargo test --locked
```

打包需要 Python 3。在 macOS 上用 Bash 运行 [scripts/package-macos.sh](scripts/package-macos.sh)。在 Windows 上安装 NSIS，再用 PowerShell 7 运行 [scripts/package-windows.ps1](scripts/package-windows.ps1)。脚本会校验下载的 OpenSlide 文件，并将安装包写入 `dist/`。

发布前，将 `Cargo.toml` 和 `Cargo.lock` 中的项目版本同步，在 GitHub 仓库中将 Pages 的发布源设为 **GitHub Actions**，并在部署环境中仅允许 `v*` 标签。只有推送以 `v` 开头的新标签才会触发工作流，推送到 `main` 或提交 PR 均不会触发。标签须与项目版本匹配，例如 `v0.3.0`，补丁号为零时也可省略，例如 `1.0.0` 可用 `v1.0`。验证通过后，[发布工作流](.github/workflows/packages.yml) 会为 Apple Silicon 和 Intel Mac 分别构建 DMG，并生成 Windows x64 安装包。工作流使用包内的可执行文件检查像素值和切片顺序，通过后将安装包部署到 GitHub Pages。要在本机预览下载页，运行 `python3 web/build.py`，然后打开 `dist/site/index.html`。

## 许可证

BitPath Viewer 采用 [MIT 许可证](LICENSE)。随包分发的第三方组件各自遵循其许可证。

### 第三方组件

安装包包含 [OpenSlide 4.0.1 运行库](https://github.com/openslide/openslide-bin/releases/tag/v4.0.1.2)、许可声明和对应的源码归档。Rust 依赖版本由 [Cargo.lock](Cargo.lock) 锁定。原生组件包括用于静态 WebP 大图的 libwebp、用于 JPEG-LS 的 CharLS、用于 JPEG 2000 的 OpenJPEG，以及负责色彩管理的 Little CMS。

BitPath Sans SC 是 Noto Sans CJK SC Regular 的字体子集，按 [SIL 开源字体许可证](assets/OFL-NotoSansCJK.txt) 分发。KFB 文件头和图块的数据布局来自 Bitroc AI 的 `bitpath` 仓库（提交 `b8232f0` 中的 `src-tauri/src/kfb.rs`）。
