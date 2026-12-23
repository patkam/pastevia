import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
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
  type Lang,
  type Path,
  REPO,
  searchFile,
} from "./site.ts";
import { TEXT } from "./text.ts";

export type Assets = { css: string[]; js: string[]; csp: boolean };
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
  const other = lang === "th" ? "en" : "th";
  const nav: [Path, string][] = [
    ["/docs/", t.docs],
    ["/download/", t.download],
    ["/security/", t.security],
    ["/faq/", t.faq],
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
        <header className="wrap flex flex-wrap items-center gap-x-6 gap-y-1 py-4">
          <a className="wordmark" href={href(lang, "/")}>
            Pastevia
          </a>
          <nav
            aria-label={t.mainNav}
            className="order-last -mx-1.5 flex basis-full flex-wrap sm:order-none sm:mx-0 sm:basis-auto"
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
          <a
            className="nav-link ml-auto"
            href={href(other, path ?? "/")}
            hrefLang={other}
            lang={other}
          >
            {t.otherLang}
          </a>
        </header>
        <main id="main" tabIndex={-1}>
          {children}
        </main>
        <footer className="mt-24 border-t py-8">
          <nav
            aria-label={t.footerNav}
            className="wrap flex flex-wrap gap-x-6 gap-y-2 text-sm"
          >
            <a href={href(lang, "/changelog/")}>{t.changelog}</a>
            <a href={href(lang, "/open-source/")}>{t.openSource}</a>
            <a href={href(lang, "/security/")}>{t.security}</a>
            <a href={REPO}>GitHub</a>
            <a href={`${REPO}/blob/main/LICENSE`}>{t.license}</a>
          </nav>
        </footer>
      </body>
    </html>
  );
}

function Title({ children, lead }: { children: string; lead: string }) {
  return (
    <div className="pt-10 pb-8 sm:pt-16">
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

function Landing({ lang, releases }: { lang: Lang; releases: Release[] }) {
  const t = TEXT[lang];
  const ready = newest(releases, "windows") !== null;
  const actions: [Path, string][] = [
    ["/download/", t.goDownload],
    ["/docs/install/", t.goInstall],
  ];
  if (!ready) actions.shift();
  return (
    <>
      <div className="hero">
        <section className="hero-from">
          <p className="device">{t.fromDevice}</p>
          <h1 className="hero-line">
            <span className="picked">{t.hero[0]}</span>{" "}
            <span className="picked">{t.hero[1]}</span>
          </h1>
          <p className="lead mt-6">{t.heroSummary}</p>
          <p className="mt-8 flex flex-wrap gap-3">
            {actions.map(([to, label], i) => (
              <a
                key={to}
                className={i === 0 ? "button" : "button button-quiet"}
                href={href(lang, to)}
              >
                {label}
              </a>
            ))}
          </p>
        </section>
        <div className="hero-to" aria-hidden="true">
          <p className="device">{t.toDevice}</p>
          <p className="hero-line pasted">
            <span>{t.hero[0]}</span>
            <span className="caret-line">{t.hero[1]}</span>
          </p>
          <p className="mt-6 opacity-80">{t.toSummary}</p>
        </div>
      </div>

      <section className="wrap band">
        <h2 className="section-title">{t.stepsTitle}</h2>
        <ol className="mt-8 grid gap-8 md:grid-cols-3">
          {t.steps.map(([name, text], i) => (
            <li key={name} className="flex gap-4">
              <span className="step" aria-hidden="true">
                {i + 1}
              </span>
              <div>
                <h3 className="font-semibold">{name}</h3>
                <p className="mt-1 text-muted-foreground">{text}</p>
              </div>
            </li>
          ))}
        </ol>
      </section>

      <section className="wrap band split">
        <h2 className="section-title">{t.betaTitle}</h2>
        <div>
          <p className="lead">{t.beta}</p>
          <p className="mt-4">
            <a className="text-link" href={href(lang, "/open-source/#help")}>
              {t.betaLink}
            </a>
          </p>
        </div>
      </section>

      <section className="wrap band split">
        <h2 className="section-title">{t.carriesTitle}</h2>
        <div className="prose">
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
      </section>

      <section className="wrap band split">
        <div>
          <h2 className="section-title">{t.relayTitle}</h2>
          <p className="mt-4 text-muted-foreground">{t.relayText}</p>
          <p className="mt-4">
            <a className="text-link" href={href(lang, "/docs/relay/")}>
              {t.relayLink}
            </a>
          </p>
        </div>
        <div>
          <div className="grid gap-8 sm:grid-cols-2">
            <div>
              <h3 className="font-semibold">{t.relaySees}</h3>
              <ul className="mt-2 space-y-1.5">
                {t.relaySeesList.map((item) => (
                  <li key={item}>{item}</li>
                ))}
              </ul>
            </div>
            <div>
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
          <p className="mt-6 text-sm text-muted-foreground">
            {t.relayException}
          </p>
        </div>
      </section>

      <section className="wrap band split">
        <div>
          <h2 className="section-title">{t.platformsTitle}</h2>
          <p className="mt-4">
            <a
              className="text-link"
              href={href(lang, "/docs/platform-limits/")}
            >
              {t.platformsLink}
            </a>
          </p>
        </div>
        <dl className="divide-y">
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
            <div
              key={name}
              className="grid gap-x-6 py-3 first:pt-0 sm:grid-cols-[13rem_1fr]"
            >
              <dt className="font-semibold">{name}</dt>
              <dd>
                <span className={i < 2 ? "text-online" : undefined}>
                  {status}
                </span>
                <span className="block text-sm text-muted-foreground">
                  {detail}
                </span>
              </dd>
            </div>
          ))}
        </dl>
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
      <ul className="divide-y border-y">
        {OSES.map((os) => {
          const found = newest(releases, os);
          return (
            <li key={os} data-os={os} className="split py-6">
              <div>
                <h2 className="text-xl font-semibold">{t.os[os][0]}</h2>
                <p className={os === "windows" ? "text-online" : undefined}>
                  {os === "windows" ? t.supported : t.experimental}
                </p>
                <p className="your-system" hidden>
                  {t.yourSystem}
                </p>
              </div>
              <div>
                {found ? (
                  <Files lang={lang} release={found[0]} assets={found[1]} />
                ) : (
                  <>
                    <p>{t.noFile[os]}</p>
                    <p className="text-sm text-muted-foreground">
                      {os !== "windows" && t.os[os][1]}
                    </p>
                  </>
                )}
              </div>
            </li>
          );
        })}
      </ul>
      <p className="mt-6">
        <a className="text-link" href={`${REPO}/blob/main/README.md`}>
          {t.buildIt}
        </a>
      </p>
      <section className="mt-14 max-w-2xl">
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
      <ul className="mt-8 divide-y border-y">
        {DOCS.map((name) => {
          const { title, summary } = doc(lang, name);
          return (
            <li key={name} className="split py-4">
              <a
                className="text-link font-semibold"
                href={href(lang, `/docs/${name}/`)}
              >
                {title}
              </a>
              <p className="text-muted-foreground">{summary}</p>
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
    <div className="wrap gap-14 pt-6 lg:grid lg:grid-cols-[15rem_minmax(0,1fr)] lg:pt-14">
      <aside className="text-sm">
        <Search lang={lang} />
        <nav aria-label={t.docs} className="mt-6">
          <a className="nav-link -ml-2" href={href(lang, "/docs/")}>
            {t.allDocs}
          </a>
          <ul className="mt-2 hidden lg:block">
            {DOCS.map((other) => (
              <li key={other}>
                <a
                  className="nav-link -ml-2"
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
        <nav aria-label={t.onThisPage} className="mt-6 border-l pl-4 text-sm">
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
