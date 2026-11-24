# Windows 发布约定

- 每次正式版本构建必须同时打包公版和私有版，使用 `npm run desktop:build`；GNU 环境通过 `build-local.sh` 调用同一入口。
- 仅对已编译的 EXE 重新打包时，使用 `npm run desktop:package -- -ReleaseDir <release目录> -Target <目标三元组>`。该入口仍执行单元测试、视觉资源校验和 NSIS 安装集成测试。
- 唯一正式分发目录为 `dist/windows/current/public/` 和 `dist/windows/current/private/`。产物使用固定名称，不新建日期目录，不累积历史 ZIP、EXE 或私有打包缓存。
- 在 `.candidate` 生成并验证两版，全部通过才整体替换 `current`。失败保留上次通过的版本；切换期间暂存的 `.previous` 在成功后删除。不得先删除当前可用版本再开始构建。
- 真实模型配置放在被 Git 忽略的 `private/withtype-model-profile.json`，或由 `WITHTYPE_PRIVATE_PROFILE` 指定；不得放进会被覆盖的发布目录，也不得提交到仓库。公版不得包含私有配置或密钥。
- 只清理明确属于构建流程的临时文件和被新发布取代的产物。保留源码、私有配置、用户数据以及用于增量编译的 `src-tauri/target` 缓存。
