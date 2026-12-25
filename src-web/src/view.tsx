import {
  ArrowLeft,
  ArrowRight,
  ChevronDown,
  Menu,
  MonitorSmartphone,
  Send,
  Settings,
} from "lucide-react";
import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Badge } from "../../src-app/components/ui/badge.tsx";
import {
  Card,
  CardContent,
  CardHeader,
} from "../../src-app/components/ui/card.tsx";
import { Input } from "../../src-app/components/ui/input.tsx";
import { LinkButton } from "../../src-app/components/ui/link-button.tsx";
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
  const menu = nav.map(([to, label]) => (
    <a
      key={to}
      className="nav-link"
      href={href(lang, to)}
      aria-current={current(to)}
    >
      {label}
    </a>
  ));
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
          <div className="wrap flex h-15 items-center gap-2">
            <a className="wordmark sm:mr-3" href={href(lang, "/")}>
              <Logo className="size-6" />
              Pastevia
            </a>
            <nav aria-label={t.mainNav} className="hidden gap-0.5 md:flex">
              {menu}
            </nav>
            <a className="nav-link ml-auto hidden sm:inline-flex" href={REPO}>
              GitHub
            </a>
            <nav aria-label={t.languages} className="languages ml-auto sm:ml-0">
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
            <details className="site-menu md:hidden">
              <summary aria-label={t.menu}>
                <Menu aria-hidden="true" className="size-5" />
              </summary>
              <nav aria-label={t.mainNav}>
                {menu}
                <a className="nav-link sm:hidden" href={REPO}>
                  GitHub
                </a>
              </nav>
            </details>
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

function Demo({ lang }: { lang: Lang }) {
  const { demo, fromDevice, toDevice } = TEXT[lang];
  const icons = [Send, MonitorSmartphone, Settings];
  return (
    <div className="demo" aria-hidden="true">
      <div className="window">
        <p className="window-title">{`Pastevia · ${fromDevice}`}</p>
        <div className="grid sm:grid-cols-[8.5rem_minmax(0,1fr)]">
          <ul className="hidden border-r bg-sidebar p-2 text-[0.8125rem] sm:block">
            {demo.menu.map((label, i) => {
              const Icon = icons[i];
              return (
                <li key={label} className="demo-tab">
                  <Icon className="size-3.5" />
                  {label}
                </li>
              );
            })}
          </ul>
          <div className="flex flex-col gap-3 bg-background p-3">
            <Card>
              <CardContent className="gap-0 px-3 py-2.5 text-base leading-loose">
                <span>
                  <span className="picked">{demo.text[0]}</span>
                </span>
                <span>
                  <span className="picked">{demo.text[1]}</span>
                </span>
              </CardContent>
            </Card>
            <Card>
              <p className="border-b px-3 py-1.5 font-semibold">
                {demo.paired}
              </p>
              <p className="flex items-center gap-2 px-3 py-2">
                <span className="size-2 rounded-full bg-online" />
                <span className="flex-1">
                  {toDevice}{" "}
                  <span className="text-muted-foreground">{demo.online}</span>
                </span>
                <span className="rounded-md bg-primary px-3 py-0.5 text-primary-foreground">
                  {demo.send}
                </span>
              </p>
            </Card>
          </div>
        </div>
      </div>
      <div className="window window-to">
        <p className="window-title">{`Pastevia · ${toDevice}`}</p>
        <div className="bg-background p-3">
          <Card>
            <p className="flex justify-between gap-3 border-b px-3 py-1.5">
              <span className="font-semibold">{demo.incoming}</span>
              <span className="text-muted-foreground">{demo.from}</span>
            </p>
            <p className="pasted px-3 py-2 text-base leading-loose">
              {demo.text[0]}
              <br />
              <span className="caret-line">{demo.text[1]}</span>
            </p>
          </Card>
        </div>
      </div>
    </div>
  );
}

function Box({ title, children }: { title: string; children: ReactNode }) {
  return (
    <Card>
      <CardHeader className="px-5 py-2.5">
        <h3 className="font-semibold">{title}</h3>
      </CardHeader>
      <CardContent className="px-5 py-4">{children}</CardContent>
    </Card>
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
    <LinkButton
      key={to}
      variant={i === 0 ? "default" : "outline"}
      href={href(lang, to)}
    >
      {label}
    </LinkButton>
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
        <ol className="mt-9 grid gap-5 md:grid-cols-3">
          {t.steps.map(([name, text], i) => (
            <Card key={name} render="li" className="gap-3 p-5">
              <h3 className="flex items-center gap-3 text-lg font-semibold">
                <span className="step" aria-hidden="true">
                  {i + 1}
                </span>
                {name}
              </h3>
              <p className="text-muted-foreground">{text}</p>
            </Card>
          ))}
        </ol>
      </Section>

      <Section title={t.carriesTitle}>
        <Card className="prose mt-8 max-w-none">
          <div className="scroll boxed-table">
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
        </Card>
      </Section>

      <Section band title={t.relayTitle} lead={t.relayText}>
        <div className="mt-8 grid gap-5 md:grid-cols-2">
          <Box title={t.relaySees}>
            <ul className="space-y-1.5">
              {t.relaySeesList.map((item) => (
                <li key={item}>{item}</li>
              ))}
            </ul>
          </Box>
          <Box title={t.relayBlind}>
            <ul className="space-y-1.5">
              {t.relayBlindList.map((item) => (
                <li key={item}>
                  <span className="sealed">{item}</span>
                </li>
              ))}
            </ul>
          </Box>
        </div>
        <p className="mt-5 text-sm text-muted-foreground">{t.relayException}</p>
        <p className="mt-3">
          <a className="text-link" href={href(lang, "/docs/relay/")}>
            {t.relayLink}
          </a>
        </p>
      </Section>

      <Section title={t.platformsTitle}>
        <ul className="mt-8 grid gap-5 sm:grid-cols-2 lg:grid-cols-3">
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
            <Card key={name} render="li" className="gap-1.5 p-5">
              <div className="flex flex-wrap items-center justify-between gap-2.5">
                <h3 className="font-semibold">{name}</h3>
                <Badge variant={i < 2 ? "success" : "secondary"}>
                  {status}
                </Badge>
              </div>
              <p className="text-muted-foreground">{detail}</p>
            </Card>
          ))}
        </ul>
        <p className="mt-5">
          <a className="text-link" href={href(lang, "/docs/platform-limits/")}>
            {t.platformsLink}
          </a>
        </p>
      </Section>

      <section className="bg-primary py-14 text-primary-foreground">
        <div className="wrap flex flex-wrap items-center justify-between gap-x-10 gap-y-6">
          <div className="max-w-2xl">
            <h2 className="section-title">{t.betaTitle}</h2>
            <p className="mt-2.5 text-[1.0625rem]">{t.beta}</p>
          </div>
          <LinkButton
            className="border-transparent bg-primary-foreground text-primary hover:bg-primary-foreground/90 focus-visible:ring-primary-foreground focus-visible:ring-offset-primary"
            href={href(lang, "/open-source/#help")}
          >
            {t.betaLink}
          </LinkButton>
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
    <div key={asset.name} className="rounded-md bg-muted p-4">
      <LinkButton href={asset.url}>{t.downloadFile(asset.name)}</LinkButton>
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
            <Card
              key={os}
              render="li"
              data-os={os}
              className="gap-3.5 p-6 has-[.your-system:not([hidden])]:border-accent has-[.your-system:not([hidden])]:ring-1 has-[.your-system:not([hidden])]:ring-accent"
            >
              <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                <h2 className="text-xl font-semibold">{t.os[os][0]}</h2>
                <Badge variant={os === "windows" ? "success" : "secondary"}>
                  {os === "windows" ? t.supported : t.experimental}
                </Badge>
                <p className="your-system ml-auto" hidden>
                  {t.yourSystem}
                </p>
              </div>
              {found ? (
                <Files lang={lang} release={found[0]} assets={found[1]} />
              ) : (
                <>
                  <p>{t.noFile[os]}</p>
                  {os !== "windows" && (
                    <p className="text-sm text-muted-foreground">
                      {t.os[os][1]}
                    </p>
                  )}
                </>
              )}
            </Card>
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
      {releases.length === 0 && (
        <Card className="max-w-2xl p-6">
          <p>{t.noReleases}</p>
        </Card>
      )}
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
      <Input id="search" type="search" autoComplete="off" className="mt-1" />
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
      <ul className="mt-8 grid gap-4 md:grid-cols-2 lg:grid-cols-3">
        {DOCS.map((name) => {
          const { title, summary } = doc(lang, name);
          return (
            <li key={name} className="grid">
              <a className="box-link" href={href(lang, `/docs/${name}/`)}>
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
  const previous = DOCS[at - 1];
  const next = DOCS[at + 1];
  const links = (
    <ul>
      <li>
        <a className="side-link" href={href(lang, "/docs/")}>
          {t.allDocs}
        </a>
      </li>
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
  );
  return (
    <div className="wrap gap-10 lg:grid lg:grid-cols-[14.5rem_minmax(0,1fr)]">
      <aside className="flex flex-col gap-4 pt-6 text-sm lg:sticky lg:top-15 lg:h-[calc(100dvh-3.75rem)] lg:overflow-y-auto lg:pt-9 lg:pb-8">
        <Search lang={lang} />
        <details className="page-menu lg:hidden">
          <summary>
            {title}
            <ChevronDown aria-hidden="true" className="size-4 shrink-0" />
          </summary>
          <nav aria-label={t.docs}>{links}</nav>
        </details>
        <nav aria-label={t.docs} className="hidden lg:block">
          {links}
        </nav>
      </aside>
      <div className="min-w-0 pt-6 lg:pt-9">
        <h1 className="page-title">{title}</h1>
        <p className="lead mt-3">{summary}</p>
        <nav
          aria-label={t.onThisPage}
          className="toc mt-6 max-w-[42rem] text-sm"
        >
          <p className="border-b px-4 py-2 font-semibold">{t.onThisPage}</p>
          <ul className="px-4 py-2.5">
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
          className="mt-12 grid max-w-[42rem] gap-3 border-t pt-5 sm:grid-cols-2"
        >
          {previous && (
            <a className="box-link" href={href(lang, `/docs/${previous}/`)}>
              <span className="flex items-center gap-1.5 text-sm text-muted-foreground">
                <ArrowLeft aria-hidden="true" className="size-4" />
                {t.previous}
              </span>
              <span className="font-medium">{doc(lang, previous).title}</span>
            </a>
          )}
          {next && (
            <a
              className="box-link text-right sm:col-start-2"
              href={href(lang, `/docs/${next}/`)}
            >
              <span className="flex items-center justify-end gap-1.5 text-sm text-muted-foreground">
                {t.next}
                <ArrowRight aria-hidden="true" className="size-4" />
              </span>
              <span className="font-medium">{doc(lang, next).title}</span>
            </a>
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
          <h2
            key={s.id}
            className="section-title mt-12 mb-4 [&:nth-child(2)]:mt-0"
          >
            {s.text}
          </h2>
        ) : (
          <details key={s.id} className="question">
            <summary>
              <h3 className="flex-1">{s.text}</h3>
              <ChevronDown aria-hidden="true" className="size-4 shrink-0" />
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
