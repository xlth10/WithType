# typefree · 宣纸跳墨 v3

理念由用户明确为“墨珠在宣纸上跳动”。浅宣纸、圆墨珠和轻盈的起落是主体；三颗墨珠集中成一个紧凑的图标，移除旧 v2 的长 S 轨迹与月牙高光。

使用 Taste Skill 的品牌保留、小尺寸可读性与整体一致性原则，配合 icon-designer 的 ChatGPT Images 2.0 工作流。实际调用内置 image_gen；具体模型版本未由工具暴露。首次探索方向随用户修订撤回，最终采用宣纸轮次 C，并完成针对性的材质修订。Windows 产品采用 PNG/ICO/SVG，未生成无关的 iOS 资产。

当前提交保留可编辑 SVG、运行时图标资源和导出校验记录，生成的 1024px 母版由 `scripts/generate_ink_v3_icon.py` 复现。

资源：

- `public/assets/typefree-ink-v3.svg`：前端共用图标与浏览器 favicon。
- `src-tauri/icons/ink-v3/`：当前 Tauri bundle 使用的 PNG、ICO 和 macOS ICNS 资源。
- `exploration/`：产品分析、方向、提示词与评分，作为过程证据保留。
- `selected/asset-validation.json`：导出尺寸、透明意图与多帧核验。

复生成：`python scripts/generate_ink_v3_icon.py`，依赖 Pillow。新的 AppIcon、favicon、Tauri bundle、托盘/窗口内嵌图标、NSIS installerIcon 指向 v3。

最终几何源属于对选定概念的生产重建，不依赖生成图作为运行资源，也不覆写用户原图或旧版资产。

验证结果与边界见 [validation.md](validation.md) 和 [selected/asset-validation.json](selected/asset-validation.json)。
