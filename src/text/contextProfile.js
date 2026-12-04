// Match local app names and bundle IDs. Window titles never enter this module.
const profiles = {
  code: ["code", "vscode", "code insiders", "visual studio code", "visual studio code - insiders", "com.microsoft.vscode", "com.microsoft.vscodeinsiders", "cursor", "com.todesktop.230313mzl4w4u92", "zed", "dev.zed.zed", "terminal", "com.apple.terminal", "windowsterminal", "iterm", "iterm2", "com.googlecode.iterm2", "warp", "dev.warp.warp-stable"],
  chat: ["微信", "wechat", "weixin", "com.tencent.xinwechat", "飞书", "feishu", "lark", "larksuite", "com.bytedance.macos.feishu", "slack", "com.tinyspeck.slackmacgap", "discord", "com.hnc.discord", "telegram", "ru.keepcoder.telegram"],
  mail: ["mail", "com.apple.mail", "outlook", "olk", "microsoft outlook", "com.microsoft.outlook", "spark", "spark desktop", "com.readdle.smartemail-mac"],
  doc: ["notion", "notion.id", "obsidian", "md.obsidian", "word", "winword", "microsoft word", "com.microsoft.word", "飞书文档", "feishu docs", "lark docs"],
};
const profileByApp = new Map(Object.entries(profiles).flatMap(([profile, names]) => names.map((name) => [name, profile])));

const STYLE_HINTS = new Map([
  ["code", "保留英文技术术语、标识符及其大小写、驼峰和下划线；不要把术语或代码片段意译成中文。"],
  ["chat", "保持自然口语和简短节奏；短句结尾不必强行补句号。"],
  ["mail", "用清晰的段落和礼貌的语气；不要增加输入里没有的称呼、人名或承诺。"],
  ["doc", "并列事项或步骤可以排成规整的条目；保留原文层次，不虚构栏目。"],
]);

export function resolveContextProfile(app, enabled = true) {
  if (!enabled || typeof app !== "string") return "general";
  const name = app.trim().toLowerCase().replace(/\.(?:app|exe)$/, "");
  return profileByApp.get(name) || "general";
}

export function contextStyleHint(profile) {
  return STYLE_HINTS.get(profile) || "";
}
