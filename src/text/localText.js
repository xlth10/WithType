// 本地文字处理纯函数：个人词典替换与轻度清理。
// 只依赖标准 JS，不引入 React / Tauri / 浏览器专有 API，
// 这样 node --test 可以直接引入本文件做单元测试。

/**
 * 解析「正确写法=误写1|误写2」格式的词典。
 * 返回按 variant 长度降序排列的替换项，避免短词先替换掉长词的一部分。
 */
export function parseCorrections(raw) {
  if (typeof raw !== "string") return [];
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean)
    .flatMap((line) => {
      const [target, variants] = line.split("=");
      if (!target || !variants) return [];
      return variants.split("|").map((variant) => ({ target: target.trim(), variant: variant.trim() }));
    })
    .filter((item) => item.target && item.variant && item.target !== item.variant)
    .sort((a, b) => b.variant.length - a.variant.length);
}

/** 按个人词典做纯字符串替换。 */
export function applyVocabulary(text, vocabulary) {
  if (typeof text !== "string") return "";
  let output = text;
  for (const item of parseCorrections(vocabulary)) {
    output = output.split(item.variant).join(item.target);
  }
  return output;
}

/**
 * 轻度清理：只去掉明显的口语赘词并规范标点，不改写句子结构、不动数字和否定词。
 * 注意这里用 \s 匹配空白，会把被标点包裹的换行一并压平，这是有意的：
 * 该模式定位是「比原文干净一点」，结构整理交给文字模型。
 */
export function lightlyCleanText(text) {
  if (typeof text !== "string") return "";
  return text
    .replace(/(^|[，。！？,.!?\s])(嗯+|呃+|那个|然后呢|就是说)(?=([，。！？,.!?\s]|$))/g, "$1")
    .replace(/[ \t]+/g, " ")
    .replace(/\s*([，。！？,.!?])\s*/g, "$1")
    .replace(/([，。！？,.!?])\1+/g, "$1")
    .trim();
}

/** 固定版 Typefree 的短句直出：去掉 ASR 常加的末尾句号，保留问号和感叹号。 */
export function stripShortTrailingFullStop(text) {
  return String(text || "").trim().replace(/。+$/u, "");
}

/**
 * 短句兜底去口水词（用于未配置文字服务或文字服务失败时的安全回退）：
 * 只删明显的句首/句间口水垫词，不修改实词和否定结构；若删空则保留原文。
 */
export function cleanShortFillers(text) {
  const original = String(text || "").trim();
  if (!original) return "";
  let out = original
    .replace(/(^|[，,、。！？!?\s])(?:嗯+|呃+|额+|啊+|哦+|噢+|唉+|哎+|诶+|唔+)(?=(?:[，,、。！？!?\s]|$))/gu, "$1")
    .replace(/^(?:呃+|额+|唔+)(?=[\p{Script=Han}A-Za-z])/u, "")
    .replace(/^嗯+(?=[\p{Script=Han}A-Za-z]{2,})/u, "");
  for (let i = 0; i < 3; i += 1) {
    const next = out
      .replace(/(^|[，,、。！？!?\s])(?:那个|这个|然后呢|就是说|怎么说呢|其实|就是|对吧|反正)(?=[，,、。\s]|就是说|其实)/gu, "$1")
      .replace(/^[，,、\s]+/u, "")
      .replace(/([，,、])[，,、]+/gu, "$1");
    if (next === out) break;
    out = next;
  }
  out = out.replace(/[ \t]+/g, " ").trim();
  return out || original;
}

const LATIN_TOKEN = /(?:https?:\/\/[^\s\u4e00-\u9fff，。！？：；、（）《》「」『』【】“”‘’]+|[0-9]*[A-Za-z][A-Za-z0-9_+#-]*(?:[./-][A-Za-z0-9_+#-]+)*)/gu;

/**
 * 确定性中英混排空格规范（不压缩换行，不拆散 5万/3点/2026年/50%）：
 * 1. 中文汉字与含拉丁字母的词（如 Claude、ChatGPT、Qwen3、v2.0、URL）之间补足单个半角空格；
 * 2. 清理中文全角标点与成对中文引号/括号内侧的多余水平空白。
 */
export function formatCjkSpacing(text) {
  if (typeof text !== "string" || !text) return "";
  return text
    .split(/\r?\n/)
    .map((line) => {
      if (!line) return "";
      let out = line
        .replace(/[ \t]+([，。！？：；、）】》」』])/g, "$1")
        .replace(/([（【《「『])[ \t]+/g, "$1")
        .replace(/([，。！？：；、])[ \t]+/g, "$1");
      // 只在中文汉字与英文/URL token 边界规整为单个半角空格，保留数字成语、列表编号与换行。
      out = out.replace(new RegExp(`(\\p{Script=Han})[ \\t]*(${LATIN_TOKEN.source})`, "gu"), "$1 $2");
      out = out.replace(new RegExp(`(${LATIN_TOKEN.source})[ \\t]*(\\p{Script=Han})`, "gu"), "$1 $2");
      // 若边界前/后原本是空格，合并成单个半角空格，再清一次标点空白防止「， Claude」前出现多于零的空格。
      out = out
        .replace(/[ \t]+([，。！？：；、）】》」』])/g, "$1")
        .replace(/([（【《「『，。！？：；、])[ \t]+/g, "$1");
      return out;
    })
    .join("\n");
}

/** 按汉字、字母和数字计数，忽略空格与标点。 */
export function effectiveTextLength(text) {
  return (String(text || "").match(/[\p{L}\p{N}]/gu) || []).length;
}
