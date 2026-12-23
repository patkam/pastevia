export const REPO = "https://github.com/patkam/pastevia";
export const LANGS = ["th", "en"] as const;
export type Lang = (typeof LANGS)[number];

export const DOCS = [
  "install",
  "pairing",
  "sending",
  "relay",
  "self-host-relay",
  "platform-limits",
  "data",
  "troubleshooting",
] as const;
export type Doc = (typeof DOCS)[number];

export const PATHS = [
  "/",
  "/download/",
  "/docs/",
  ...DOCS.map((doc) => `/docs/${doc}/` as const),
  "/security/",
  "/faq/",
  "/changelog/",
  "/open-source/",
] as const;
export type Path = (typeof PATHS)[number];

export const CSP = [
  "default-src 'none'",
  "script-src 'self'",
  "style-src 'self'",
  "font-src 'self'",
  "img-src 'self'",
  "connect-src 'self'",
  "base-uri 'none'",
  "form-action 'none'",
].join("; ");

export function href(lang: Lang, path: string): string {
  return lang === "th" ? path : `/${lang}${path}`;
}

export function outFile(lang: Lang, path: Path): string {
  return `${href(lang, path).slice(1)}index.html`;
}

export function searchFile(lang: Lang): string {
  return `/search-${lang}.json`;
}
