# AGENTS.md

## 项目简介

本项目是 **usd.fan** 论坛自研的 **竞价广告中心插件**，基于 **LightSNS** 模块体系开发，采用类 Meta（Facebook）极简日预算实时竞价模式：广告主只需勾选版位（PC / 移动端信息流）、填写各端日预算并上传图文素材，支付首日费用后**免审立即上线**，系统按日预算高低实时排位并每满 24 小时滚动续扣。

- **仓库地址**：`https://github.com/usdfan/ad-center.git`
- **论坛开发文档**：`https://lightsns.com/docs`
- **模块类型**：LightSNS PC 页面模块（`module-type: "page"`, `platform: "pc"`）
- **模块 ID**：`usdfan-pc-page-ad-center`（见 `manifest.json`，修改模块 ID 时须同步更新 `src/schema.rs` 与 `frontend/module.js`）

## LightSNS 开发文档索引

在修改模块结构、清单、前后端通信或宿主扩展点时，请优先查阅官方文档（任一文档 URL 后加 `.md` 可获取纯 Markdown 版本）：

- 总览：`https://lightsns.com/docs`
- 模块开发流程：`https://lightsns.com/docs/module`
- WIT 接口定义：`https://lightsns.com/docs/module.wit`
- 后台设置表单：`https://lightsns.com/docs/module/settings`
- 宿主能力总表：`https://lightsns.com/docs/module/operations`
- 程序扩展点：`https://lightsns.com/docs/module/hooks`
- 接口钩子：`https://lightsns.com/docs/module/api-hooks`
- 定时任务：`https://lightsns.com/docs/module/tasks`
- 媒体与上传：`https://lightsns.com/docs/media`
- 广告与内容流接口：`https://lightsns.com/docs/api/ad`、`https://lightsns.com/docs/api/feed`

## 仓库目录结构

```text
.
├── Cargo.toml                    # Rust Wasm 组件配置（编译目标 wasm32-wasip2）
├── wit/
│   └── module.wit                # LightSNS 1.0.0 标准冻结接口定义
├── src/                          # Rust 后端完整源码
│   ├── lib.rs                    # handle 入口、生命周期（hook/task 注册）与事件分发
│   ├── host.rs                   # 宿主调用封装（DB 事务、主程序钱包 currency.*、通知、用户资料）
│   ├── money.rs                  # 定点数金额解析、格式化、加价剩余秒数折算补差与排名预测
│   ├── schema.rs                 # MySQL 自动建表（usdfan_ad_*）、单调竞价序号与全局配置读取
│   ├── bidding.rs                # 创建投放、24h 自动续扣巡检、中途加价补差/预约降价、在线改素材
│   ├── feed.rs                   # PC/移动端信息流接口钩子排序注入与 api.ad.report.before 统计拦截
│   └── admin.rs                  # 全站在投监控、版位底价与主程序币种设置、UID 黑名单、审计日志与统计报表
├── manifest.json                 # 模块清单（ID、版本、页面路由与子路由、Wasm 入口）
├── backend/
│   └── module.wasm               # 编译产物（由 cargo build --release --target wasm32-wasip2 生成）
├── frontend/                     # 对外暴露的前端静态资源目录（settings.adminx.json 除外）
│   ├── module.js                 # 工作台入口、导航状态、定点数工具、素材上传与系统充值弹窗联动
│   ├── view.html                 # 工作台主外壳模板（doT / LS.tpl）
│   ├── public.js                 # 创建投放页（PC/移动双端独立出价 + 0ms 实时预计排名 + 信息流预览）
│   ├── management.js             # 我的广告（加价抢位/续投开关/改素材）& 管理员 4 大管理页
│   ├── statistics.js             # 数据统计页（按端、粒度、计划查询曝光/点击/CTR）
│   ├── chart.js                  # 原生 Canvas 趋势折线图组件（window.UsdfanAdChart）
│   ├── module.css                # 工作台样式（统一 .usdfan-ad-* 命名空间，复用宿主 --ls-* 变量）
│   ├── media-placeholder.svg     # 默认占位图
│   └── settings.adminx.json      # 站点后台设置表单 schema（仅服务端读取）
├── scripts/
│   └── pack.py                   # 本地一键打包生成 .lsmod 安装包脚本（不进入生产包）
├── i18n/
│   ├── front/*.json              # 前端多语言包
│   └── rust/*.json               # 后端多语言包
└── catalog/
    ├── logo.svg                  # 模块图标
    └── cover.svg                 # 模块封面
```

## 核心业务规则速查

1. **双端独立日预算竞价**：支持勾选 `PC 信息流` 和/或 `移动端信息流`，各端填写独立日预算并按 `daily_budget DESC, rank_seq ASC` 实时排位（出价高的排第 1 黄金位，同价先到先得）。
2. **主程序币种 + 24h 滚动续费**：调用主程序 `currency.*` 统一单币种结算；创建即扣首日（24h）预算并免审上线；宿主每 60 秒调度 `billing_tick` 自动续扣到期广告，余额不足自动暂停并发站内通知；已扣当期费用不按小时退还。
3. **在投改价防白嫖**：周期内**调高预算**按剩余秒数比例 `(新预算 - 旧预算) × 剩余秒数 / 86400`（向上进位，最低 1 个最小货币单位）当场补扣差价并立即升排名；**调低预算**记入 `next_daily_budget` 于下一轮 24h 续费生效。
4. **免审改素材与永久黑名单**：在投期间允许随时修改标题/文案/配图/链接并立即生效，修改前后快照写入 `usdfan_ad_logs`；管理员一键“违规拉黑”立即强制下架该 UID 名下全部广告（当期不退费）并永久禁止其再次使用广告中心。

## 构建、测试与打包命令（优先使用 GitHub Actions 云端编译）

> **重要磁盘约束**：本机磁盘空间紧张，**禁止在本机直接运行 `cargo build` 或安装大型 Rust 编译目标**。修改源码后提交并推送至 GitHub，由 `.github/workflows/build.yml` 在云端自动完成测试、编译 `backend/module.wasm` 与打包 `.lsmod`，再从 GitHub Actions Artifacts / Releases 下载成品。

```bash
# 如需在空间充裕的机器/CI 中手动构建：
cargo test --lib
cargo build --release --target wasm32-wasip2
cp target/wasm32-wasip2/release/usdfan_pc_page_ad_center.wasm backend/module.wasm
python3 scripts/pack.py
```

## 前端架构与开发约束

- **无打包器、无 jQuery**：`frontend/` 下文件直接由宿主静态下发，`$` 为 `undefined`，必须使用原生 DOM API。
- **转义安全**：任何用户输入或接口字段拼入 HTML 时必须经 `app.esc(...)` 转义。
- **金额精度**：所有前后端金额传递均使用十进制字符串（禁止使用浮点数直接提交金额），计算统一走 `src/money.rs` 与 `app.parseUnits` / `app.formatUnits`。
