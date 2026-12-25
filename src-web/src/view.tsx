import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Logo } from "../../src-app/components/ui/logo.tsx";
import { doc, page } from "./content.ts";
import {
  type Rendered,
  renderNotes,
  renderPage,
  sections,
} from "./markdown.ts";
import type { Asset, Os, Release } from "./releases.ts";
import {
  CSP,
  DOCS,
  type Doc,
  href,
  LANGS,
  type Lang,
  type Path,
  REPO,
  searchFile,
} from "./site.ts";
import { TEXT } from "./text.ts";

export type Assets = { css: string[]; js: string[]; csp: boolean };
const LANG_LABEL = { th: "ไทย", en: "EN" };

type Body = { title: string; summary: string; body: ReactNode };

const OSES: Os[] = ["windows", "macos", "linux", "android", "ios"];

function Html({ html, className }: { html: string; className: string }) {
  return (
    <div
      className={className}
      // biome-ignore lint/security/noDangerouslySetInnerHtml: markdown-it runs with raw HTML off
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
}

function Shell({
  lang,
  path,
  assets,
  title,
  summary,
  children,
}: {
  lang: Lang;
  path: Path | null;
  assets: Assets;
  title: string;
  summary: string;
  children: ReactNode;
}) {
  const t = TEXT[lang];
  const nav: [Path, string][] = [
    ["/docs/", t.docs],
    ["/download/", t.download],
    ["/security/", t.security],
    ["/faq/", t.faq],
  ];
  const footer: [string, [string, string][]][] = [
    [
      t.product,
      [
        [href(lang, "/download/"), t.download],
        [href(lang, "/docs/"), t.docs],
        [href(lang, "/changelog/"), t.changelog],
      ],
    ],
    [
      t.project,
      [
        [href(lang, "/open-source/"), t.openSource],
        [href(lang, "/security/"), t.security],
        [REPO, "GitHub"],
        [`${REPO}/issues`, t.issues],
      ],
    ],
  ];
  const current = (to: Path) =>
    path === to ? "page" : path?.startsWith(to) ? "true" : undefined;
  return (
    <html lang={lang}>
      <head>
        <meta charSet="utf-8" />
        {assets.csp && (
          <meta httpEquiv="Content-Security-Policy" content={CSP} />
        )}
        <meta name="viewport" content="width=device-width, initial-scale=1" />
        <meta name="referrer" content="no-referrer" />
        <title>{path === "/" ? title : `${title} | Pastevia`}</title>
        <meta name="description" content={summary} />
        <link rel="icon" href="/favicon.svg" type="image/svg+xml" />
        {assets.css.map((file) => (
          <link key={file} rel="stylesheet" href={file} />
        ))}
        {assets.js.map((file) => (
          <script key={file} type="module" src={file} />
        ))}
      </head>
      <body>
        <a className="skip" href="#main">
          {t.skip}
        </a>
        <header className="site-header">
          <div className="wrap flex flex-wrap items-center gap-x-5 pt-2.5 pb-1 md:h-15 md:flex-nowrap md:py-0">
            <a className="wordmark" href={href(lang, "/")}>
              <Logo className="size-6" />
              Pastevia
            </a>
            <nav
              aria-label={t.mainNav}
              className="order-last -mx-1.5 flex basis-full flex-wrap md:order-none md:mx-0 md:basis-auto"
            >
              {nav.map(([to, label]) => (
                <a
                  key={to}
                  className="nav-link"
                  href={href(lang, to)}
                  aria-current={current(to)}
                >
                  {label}
                </a>
              ))}
            </nav>
            <a className="nav-link ml-auto" href={REPO}>
              GitHub
            </a>
            <nav aria-label={t.languages} className="languages">
              {LANGS.map((option) => (
                <a
                  key={option}
                  href={href(option, path ?? "/")}
                  hrefLang={option}
                  lang={option}
                  aria-current={option === lang ? "true" : undefined}
                >
                  {LANG_LABEL[option]}
                </a>
              ))}
            </nav>
          </div>
        </header>
        <main id="main" tabIndex={-1}>
          {children}
        </main>
        <footer className="site-footer">
          <div className="wrap flex flex-wrap justify-between gap-x-10 gap-y-8">
            <div className="max-w-xs">
              <p className="font-semibold text-foreground">Pastevia</p>
              <p className="mt-1">{t.tagline}</p>
              <p className="mt-2.5">
                <a href={`${REPO}/blob/main/LICENSE`}>{t.license}</a>
              </p>
            </div>
            <div className="flex flex-wrap gap-x-12 gap-y-6">
              {footer.map(([name, links]) => (
                <nav key={name} aria-label={name}>
                  <p className="font-semibold text-foreground">{name}</p>
                  <ul>
                    {links.map(([to, label]) => (
                      <li key={to}>
                        <a className="inline-block py-1" href={to}>
                          {label}
                        </a>
                      </li>
                    ))}
                  </ul>
                </nav>
              ))}
            </div>
          </div>
        </footer>
      </body>
    </html>
  );
}

function Title({ children, lead }: { children: string; lead: string }) {
  return (
    <div className="pt-9 pb-8 md:pt-12">
      <h1 className="page-title">{children}</h1>
      <p className="lead mt-3">{lead}</p>
    </div>
  );
}

function newest(releases: Release[], os: Os): [Release, Asset[]] | null {
  for (const release of releases) {
    const assets = release.assets.filter((a) => a.os === os);
    if (assets.length > 0) return [release, assets];
  }
  return null;
}

function Section({
  title,
  lead,
  band,
  children,
}: {
  title: string;
  lead?: string;
  band?: boolean;
  children: ReactNode;
}) {
  return (
    <section className={band ? "band" : "py-14 md:py-18"}>
      <div className="wrap">
        <h2 className="section-title">{title}</h2>
        {lead && <p className="lead mt-3">{lead}</p>}
        {children}
      </div>
    </section>
  );
}

function Badge({ good, children }: { good: boolean; children: string }) {
  return (
    <span className={good ? "badge badge-good" : "badge"}>{children}</span>
  );
}

function Demo({ lang }: { lang: Lang }) {
  const { demo, fromDevice, toDevice } = TEXT[lang];
  return (
    <div className="demo" aria-hidden="true">
      <div className="window">
        <p className="window-title">{`Pastevia · ${fromDevice}`}</p>
        <div className="p-4">
          <p className="font-semibold">{demo.title}</p>
          <p className="demo-text">
            <span className="picked">{demo.text[0]}</span>
            <br />
            <span className="picked">{demo.text[1]}</span>
          </p>
          <p className="mt-3 flex items-center gap-2 rounded-md border px-3 py-2">
            <span className="size-2 rounded-full bg-online" />
            <span className="flex-1">
              {toDevice}{" "}
              <span className="text-muted-foreground">{demo.online}</span>
            </span>
            <span className="rounded-md bg-primary px-3 py-0.5 text-primary-foreground">
              {demo.send}
            </span>
          </p>
        </div>
      </div>
      <div className="window window-to">
        <p className="window-title">{`Pastevia · ${toDevice}`}</p>
        <div className="p-4">
          <p className="flex justify-between gap-3">
            <span className="font-semibold">{demo.incoming}</span>
            <span className="text-muted-foreground">{demo.from}</span>
          </p>
          <p className="demo-text pasted">
            {demo.text[0]}
            <br />
            <span className="caret-line">{demo.text[1]}</span>
          </p>
        </div>
      </div>
    </div>
  );
}

function Landing({ lang, releases }: { lang: Lang; releases: Release[] }) {
  const t = TEXT[lang];
  const ready = newest(releases, "windows") !== null;
  const links: [Path, string][] = [
    ["/download/", t.goDownload],
    ["/docs/install/", t.goInstall],
  ];
  if (!ready) links.shift();
  const actions = links.map(([to, label], i) => (
    <a
      key={to}
      className={i === 0 ? "button" : "button button-quiet"}
      href={href(lang, to)}
    >
      {label}
    </a>
  ));
  return (
    <>
      <div className="wrap grid items-center gap-10 pt-10 pb-16 lg:grid-cols-[minmax(0,.9fr)_minmax(0,1.1fr)] lg:gap-12 lg:pt-16">
        <div>
          <h1 className="hero-title">
            <span>{t.hero[0]}</span> <span>{t.hero[1]}</span>
          </h1>
          <p className="lead mt-5">{t.heroSummary}</p>
          <div className="mt-7 flex flex-wrap gap-2.5">{actions}</div>
        </div>
        <Demo lang={lang} />
      </div>

      <Section band title={t.stepsTitle}>
        <ol className="mt-9 grid gap-7 md:grid-cols-3">
          {t.steps.map(([name, text], i) => (
            <li key={name} className="flex gap-3.5">
              <span className="step" aria-hidden="true">
                {i + 1}
              </span>
              <div>
                <h3 className="text-lg font-semibold">{name}</h3>
                <p className="mt-1 text-muted-foreground">{text}</p>
              </div>
            </li>
          ))}
        </ol>
      </Section>

      <Section title={t.carriesTitle}>
        <div className="prose mt-7 max-w-none">
          <div className="scroll">
            <table>
              <thead>
                <tr>
                  {t.carriesHead.map((cell) => (
                    <th key={cell} scope="col">
                      {cell}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {t.carries.map(([what, size, between]) => (
                  <tr key={what}>
                    <th scope="row">{what}</th>
                    <td>{size}</td>
                    <td>{between}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      </Section>

      <Section band title={t.relayTitle} lead={t.relayText}>
        <div className="mt-8 grid gap-5 md:grid-cols-2">
          <div className="card">
            <h3 className="font-semibold">{t.relaySees}</h3>
            <ul className="mt-2 space-y-1.5">
              {t.relaySeesList.map((item) => (
                <li key={item}>{item}</li>
              ))}
            </ul>
          </div>
          <div className="card">
            <h3 className="font-semibold">{t.relayBlind}</h3>
            <ul className="mt-2 space-y-1.5">
              {t.relayBlindList.map((item) => (
                <li key={item}>
                  <span className="sealed">{item}</span>
                </li>
              ))}
            </ul>
          </div>
        </div>
        <p className="mt-5 text-sm text-muted-foreground">{t.relayException}</p>
        <p className="mt-3">
          <a className="text-link" href={href(lang, "/docs/relay/")}>
            {t.relayLink}
          </a>
        </p>
      </Section>

      <Section title={t.platformsTitle}>
        <dl className="mt-8 grid gap-x-10 border-t md:grid-cols-2">
          {[
            [
              t.os.windows[0],
              t.supported,
              ready ? t.os.windows[1] : t.noFile.windows,
            ],
            [t.webClient, t.supported, t.webStatus],
            ...OSES.slice(1).map((os) => [
              t.os[os][0],
              t.experimental,
              t.os[os][1],
            ]),
          ].map(([name, status, detail], i) => (
            <div key={name} className="border-b py-3.5">
              <dt className="flex flex-wrap items-center gap-2.5 font-semibold">
                {name}
                <Badge good={i < 2}>{status}</Badge>
              </dt>
              <dd className="mt-0.5 text-muted-foreground">{detail}</dd>
            </div>
          ))}
        </dl>
        <p className="mt-5">
          <a className="text-link" href={href(lang, "/docs/platform-limits/")}>
            {t.platformsLink}
          </a>
        </p>
      </Section>

      <section className="border-t bg-muted py-14">
        <div className="wrap flex flex-wrap items-center justify-between gap-x-10 gap-y-6">
          <div className="max-w-2xl">
            <h2 className="section-title">{t.betaTitle}</h2>
            <p className="mt-3 text-muted-foreground">{t.beta}</p>
          </div>
          <a
            className="button button-quiet"
            href={href(lang, "/open-source/#help")}
          >
            {t.betaLink}
          </a>
        </div>
      </section>
    </>
  );
}

const mebibytes = (bytes: number) => `${(bytes / 1024 / 1024).toFixed(1)} MiB`;

const longDate = (lang: Lang, date: string) =>
  new Intl.DateTimeFormat(lang === "th" ? "th-TH" : "en-GB", {
    dateStyle: "long",
    timeZone: "UTC",
  }).format(new Date(date));

function Files({
  lang,
  release,
  assets,
}: {
  lang: Lang;
  release: Release;
  assets: Asset[];
}) {
  const t = TEXT[lang];
  return assets.map((asset) => (
    <div key={asset.name} className="mt-3">
      <a className="button" href={asset.url}>
        {t.downloadFile(asset.name)}
      </a>
      <dl className="facts mt-4">
        <dt>{t.version}</dt>
        <dd>
          {release.version}
          {release.prerelease && ` (${t.preRelease})`}
        </dd>
        <dt>{t.size}</dt>
        <dd>{mebibytes(asset.size)}</dd>
        <dt>SHA-256</dt>
        <dd className="font-mono text-sm break-all">{asset.sha256}</dd>
      </dl>
      <p className="mt-3">
        <a className="text-link" href={release.url}>
          {t.notes}
        </a>
      </p>
    </div>
  ));
}

function Download({ lang, releases }: { lang: Lang; releases: Release[] }) {
  const t = TEXT[lang];
  return (
    <div className="wrap">
      <Title lead={t.downloadLead}>{t.download}</Title>
      <ul className="grid gap-5 md:grid-cols-2">
        {OSES.map((os) => {
          const found = newest(releases, os);
          return (
            <li key={os} data-os={os} className="card">
              <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                <h2 className="text-xl font-semibold">{t.os[os][0]}</h2>
                <Badge good={os === "windows"}>
                  {os === "windows" ? t.supported : t.experimental}
                </Badge>
                <p className="your-system" hidden>
                  {t.yourSystem}
                </p>
              </div>
              {found ? (
                <Files lang={lang} release={found[0]} assets={found[1]} />
              ) : (
                <>
                  <p className="mt-3">{t.noFile[os]}</p>
                  <p className="text-sm text-muted-foreground">
                    {os !== "windows" && t.os[os][1]}
                  </p>
                </>
              )}
            </li>
          );
        })}
      </ul>
      <p className="mt-6">
        <a className="text-link" href={`${REPO}/blob/main/README.md`}>
          {t.buildIt}
        </a>
      </p>
      <section className="mt-14 max-w-2xl pb-6">
        <h2 className="section-title">{t.verifyTitle}</h2>
        <p className="mt-3">{t.verifyText}</p>
        <p className="mt-3">
          <a className="text-link" href={href(lang, "/docs/install/#verify")}>
            {t.verifyLink}
          </a>
        </p>
      </section>
    </div>
  );
}

function Changelog({ lang, releases }: { lang: Lang; releases: Release[] }) {
  const t = TEXT[lang];
  return (
    <div className="wrap">
      <Title lead={t.changelogSummary}>{t.changelog}</Title>
      {releases.length === 0 && <p className="border-t pt-6">{t.noReleases}</p>}
      {releases.map((release) => (
        <article key={release.version} className="split border-t py-10">
          <div>
            <h2 className="text-xl font-semibold" id={`v${release.version}`}>
              {release.version}
            </h2>
            <p>
              <time dateTime={release.date}>
                {longDate(lang, release.date)}
              </time>
            </p>
            {release.prerelease && <p>{t.preRelease}</p>}
            <p className="mt-2">
              <a className="text-link" href={release.url}>
                {t.onGitHub}
                <span className="sr-only"> ({release.version})</span>
              </a>
            </p>
          </div>
          <Html className="prose" html={renderNotes(release.notes)} />
        </article>
      ))}
    </div>
  );
}

function Search({ lang }: { lang: Lang }) {
  const t = TEXT[lang];
  return (
    <search
      hidden
      data-search={searchFile(lang)}
      data-none={t.searchNone}
      data-failed={t.searchFailed}
      data-count={t.searchCount}
    >
      <label className="text-sm font-semibold" htmlFor="search">
        {t.search}
      </label>
      <input
        id="search"
        type="search"
        autoComplete="off"
        className="mt-1 w-full"
      />
      <p role="status" className="mt-2 text-sm text-muted-foreground" />
      <ul className="results" />
    </search>
  );
}

function DocsIndex({ lang }: { lang: Lang }) {
  const t = TEXT[lang];
  return (
    <div className="wrap">
      <Title lead={t.docsSummary}>{t.docs}</Title>
      <div className="max-w-md">
        <Search lang={lang} />
      </div>
      <ul className="mt-8 grid gap-x-10 border-t md:grid-cols-2">
        {DOCS.map((name) => {
          const { title, summary } = doc(lang, name);
          return (
            <li key={name} className="border-b">
              <a className="doc-row" href={href(lang, `/docs/${name}/`)}>
                <span className="block font-medium text-accent">{title}</span>
                <span className="block text-muted-foreground">{summary}</span>
              </a>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

function DocPage({ lang, name }: { lang: Lang; name: Doc }) {
  const t = TEXT[lang];
  const { title, summary, body } = doc(lang, name);
  const { html, headings }: Rendered = renderPage(lang, body);
  const at = DOCS.indexOf(name);
  const around: [Doc | undefined, string][] = [
    [DOCS[at - 1], t.previous],
    [DOCS[at + 1], t.next],
  ];
  return (
    <div className="wrap gap-10 pt-6 lg:grid lg:grid-cols-[14.5rem_minmax(0,1fr)] lg:pt-9">
      <aside className="text-sm">
        <Search lang={lang} />
        <nav aria-label={t.docs} className="mt-6">
          <a className="side-link" href={href(lang, "/docs/")}>
            {t.allDocs}
          </a>
          <ul className="mt-2 hidden lg:block">
            {DOCS.map((other) => (
              <li key={other}>
                <a
                  className="side-link"
                  href={href(lang, `/docs/${other}/`)}
                  aria-current={other === name ? "page" : undefined}
                >
                  {doc(lang, other).title}
                </a>
              </li>
            ))}
          </ul>
        </nav>
      </aside>
      <div className="min-w-0">
        <h1 className="page-title mt-6 lg:mt-0">{title}</h1>
        <p className="lead mt-3">{summary}</p>
        <nav
          aria-label={t.onThisPage}
          className="card mt-6 max-w-[42rem] text-sm"
        >
          <p className="font-semibold">{t.onThisPage}</p>
          <ul>
            {headings
              .filter((h) => h.level === 2)
              .map((h) => (
                <li key={h.id}>
                  <a className="toc-link" href={`#${h.id}`}>
                    {h.text}
                  </a>
                </li>
              ))}
          </ul>
        </nav>
        <Html className="prose mt-8" html={html} />
        <nav
          aria-label={t.docs}
          className="mt-14 flex flex-wrap justify-between gap-4 border-t pt-5"
        >
          {around.map(
            ([to, label]) =>
              to && (
                <a
                  key={to}
                  className="text-link last:ml-auto"
                  href={href(lang, `/docs/${to}/`)}
                >
                  {label}: {doc(lang, to).title}
                </a>
              ),
          )}
        </nav>
      </div>
    </div>
  );
}

function Faq({ lang }: { lang: Lang }) {
  const { title, summary, body } = page(lang, "faq");
  return (
    <div className="wrap">
      <Title lead={summary}>{title}</Title>
      {sections(body).map((s) =>
        s.level === 1 ? (
          <h2 key={s.id} className="section-title mt-12 mb-4 first:mt-0">
            {s.text}
          </h2>
        ) : (
          <details key={s.id} className="question">
            <summary>
              <h3>{s.text}</h3>
            </summary>
            <div id={s.id} className="answer">
              <Html className="prose" html={renderPage(lang, s.body).html} />
              <a className="anchor" href={`#${s.id}`} aria-label={s.text}>
                #{s.id}
              </a>
            </div>
          </details>
        ),
      )}
    </div>
  );
}

function Article({ lang, name }: { lang: Lang; name: string }) {
  const { title, summary, updated, body } = page(lang, name);
  return (
    <div className="wrap">
      <Title lead={summary}>{title}</Title>
      {updated && (
        <p className="mb-8 text-sm text-muted-foreground">
          {TEXT[lang].updated}{" "}
          <time dateTime={updated}>{longDate(lang, updated)}</time>
        </p>
      )}
      <Html className="prose" html={renderPage(lang, body).html} />
    </div>
  );
}

function bodyFor(lang: Lang, path: Path, releases: Release[]): Body {
  const t = TEXT[lang];
  if (path === "/") {
    return {
      title: `Pastevia: ${t.hero.join(" ")}`,
      summary: t.heroSummary,
      body: <Landing lang={lang} releases={releases} />,
    };
  }
  if (path === "/download/") {
    return {
      title: t.download,
      summary: t.downloadSummary,
      body: <Download lang={lang} releases={releases} />,
    };
  }
  if (path === "/changelog/") {
    return {
      title: t.changelog,
      summary: t.changelogSummary,
      body: <Changelog lang={lang} releases={releases} />,
    };
  }
  if (path === "/docs/") {
    return {
      title: t.docs,
      summary: t.docsSummary,
      body: <DocsIndex lang={lang} />,
    };
  }
  const name = path.slice(1, -1);
  const body = path.startsWith("/docs/") ? (
    <DocPage lang={lang} name={name.slice("docs/".length) as Doc} />
  ) : name === "faq" ? (
    <Faq lang={lang} />
  ) : (
    <Article lang={lang} name={name} />
  );
  return { ...page(lang, name), body };
}

export function render(
  lang: Lang,
  path: Path,
  releases: Release[],
  assets: Assets,
): string {
  const { title, summary, body } = bodyFor(lang, path, releases);
  return `<!doctype html>${renderToStaticMarkup(
    <Shell
      lang={lang}
      path={path}
      assets={assets}
      title={title}
      summary={summary}
    >
      {body}
    </Shell>,
  )}`;
}

export function renderNotFound(assets: Assets): string {
  const { th, en } = TEXT;
  return `<!doctype html>${renderToStaticMarkup(
    <Shell
      lang="th"
      path={null}
      assets={assets}
      title={th.notFound}
      summary={th.notFoundHelp}
    >
      <div className="wrap">
        <Title lead={th.notFoundHelp}>{th.notFound}</Title>
        <a className="text-link" href="/">
          {th.home}
        </a>
        <div lang="en" className="mt-12">
          <h2 className="section-title">{en.notFound}</h2>
          <p className="mt-2">{en.notFoundHelp}</p>
          <p className="mt-4">
            <a className="text-link" href="/en/">
              {en.home}
            </a>
          </p>
        </div>
      </div>
    </Shell>,
  )}`;
}
