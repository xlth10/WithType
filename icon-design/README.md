# 图标设计档案

当前生产图标为 `ink-v3`，由 [ink-v3 设计记录](ink-v3/README.md) 维护。运行时使用的前端 SVG、Tauri 图标和安装器图标都指向 `ink-v3`。

顶层文件保留早期图标探索和评审记录，作为设计溯源资料。早期 v1/v2 生成脚本已经移除，避免继续提供无法生成当前资源的入口。历史设计不参与构建，也不会覆盖当前生产图标。

重新生成当前几何资源时使用：

```powershell
python scripts/generate_ink_v3_icon.py
```

脚本需要 Pillow。生产构建只依赖仓库中已提交的 `public/assets/typefree-ink-v3.svg` 与 `src-tauri/icons/ink-v3/` 资源。
