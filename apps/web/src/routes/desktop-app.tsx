import { createFileRoute, Link } from "@tanstack/react-router";
import { formatDate, type Language, t as translate } from "@zack/i18n";
import { type ReactNode, useState } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { getDesktopRelease, useDesktopPlatform } from "../lib/desktop-release";
import { copyTick, playSound } from "../settings/sound";
import { Button, ButtonLink } from "../ui/Button";
import { IconCheck, IconCopy, IconDownload } from "../ui/icons";

export const Route = createFileRoute("/desktop-app")({
  loader: () => getDesktopRelease(),
  head: ({ match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webAccess.desktopPageTitle"),
      },
    ],
  }),
  component: Downloads,
});

const platforms = {
  "macos-universal": {
    name: "macOS",
    detail: "webAccess.desktopMacDetail" as PlainKey,
    archive: "ZIP",
  },
  "windows-x64": {
    name: "Windows",
    detail: "webAccess.desktop64Bit" as PlainKey,
    archive: "ZIP",
  },
  "linux-x64": {
    name: "Linux",
    detail: "webAccess.desktop64Bit" as PlainKey,
    archive: "tar.gz",
  },
};
type Platform = keyof typeof platforms;

const megabytes = (bytes: number) =>
  `${Math.max(1, Math.round(bytes / 1_000_000))} MB`;

const macCommand = (origin: string, language: Language) =>
  `curl -fsSL '${origin}/install-app.sh?lang=${language}' | sh`;

const installers: Record<
  Platform,
  {
    title: PlainKey;
    shell: PlainKey;
    prompt: string;
    command: (origin: string, language: Language) => string;
  } | null
> = {
  "macos-universal": {
    title: "webAccess.desktopInstallMacTitle",
    shell: "webAccess.desktopInstallMacShell",
    prompt: "$",
    command: macCommand,
  },
  "windows-x64": {
    title: "webAccess.desktopInstallWinTitle",
    shell: "webAccess.desktopInstallWinShell",
    prompt: ">",
    command: (origin: string, language: Language) =>
      `irm '${origin}/install-app.ps1?lang=${language}' | iex`,
  },
  "linux-x64": null,
};

/** A shell command in a well; the prompt sign is decoration and not selectable. */
function Command({ prompt, children }: { prompt: string; children: string }) {
  const [beforePath, path] = children.split(/(?=\/install-app\.)/);
  return (
    <div className="well flex gap-2.5 rounded-[16px] px-2.5 py-3.5 font-mono sm:px-4 text-meta leading-[21px]">
      <span aria-hidden="true" className="text-text-3 select-none">
        {prompt}
      </span>
      <code className="min-w-0 text-text wrap-anywhere select-all">
        {beforePath}
        <wbr />
        {path}
      </code>
    </div>
  );
}

/** The install command with its copy button: the primary action where one exists. */
function InstallerCommand({
  shell,
  prompt,
  command,
}: {
  shell: string;
  prompt: string;
  command: string;
}) {
  const t = useT();
  const [copied, setCopied] = useState<boolean | null>(null);
  return (
    <>
      <p className="mt-1.5 text-body text-text-2">
        {t("webAccess.desktopInstallSteps", { shell })}
      </p>
      <div className="mt-5">
        <Command prompt={prompt}>{command}</Command>
      </div>
      <Button
        variant="primary"
        size="lg"
        wide
        className="mt-3"
        icon={copied ? <IconCheck size={18} /> : <IconCopy size={18} />}
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(command);
            copyTick();
            setCopied(true);
          } catch {
            playSound("error");
            setCopied(false);
          }
        }}
      >
        {copied ? t("webAccess.desktopCopied") : t("webAccess.desktopCopy")}
      </Button>
      <p
        role="status"
        className={copied === false ? "mt-2 text-meta text-text-2" : "sr-only"}
      >
        {copied === false
          ? t("webAccess.desktopCopyFallback")
          : copied && t("webAccess.desktopCopiedStatus")}
      </p>
    </>
  );
}

function MacDownloadHelp({
  preferred,
  command,
}: {
  preferred: boolean;
  command?: string;
}) {
  const t = useT();
  return (
    <details className="group text-meta text-text-2">
      <summary className="-mx-2 flex w-fit cursor-pointer list-none items-center gap-1.5 rounded-full px-2 py-1 outline-none hover-fine:text-text focus-visible:outline-solid [&::-webkit-details-marker]:hidden">
        <svg
          aria-hidden="true"
          viewBox="0 0 16 16"
          className="size-3 fill-none stroke-current stroke-[1.8] transition-transform duration-150 group-open:rotate-90"
        >
          <path d="m6 4 4 4-4 4" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
        {t("webAccess.desktopMacHelpSummary")}
      </summary>
      <p className="mt-1.5 pl-[18px]">{t("webAccess.desktopMacHelpBody")}</p>
      {!preferred && command && (
        <div className="mt-3 pl-[18px]">
          <Command prompt="$">{command}</Command>
        </div>
      )}
    </details>
  );
}

function ArchiveHelp({ platform }: { platform: Platform }) {
  const t = useT();
  if (platform === "macos-universal") return null;
  const executable = platform === "windows-x64" ? "Zack.exe" : "zack-desktop";
  return (
    <p className="text-meta text-text-2">
      {t("webAccess.desktopArchiveHelpPrefix")}{" "}
      <code className="font-mono text-text">{executable}</code>.
    </p>
  );
}

function Divider({ children }: { children: ReactNode }) {
  return (
    <div className="my-5 flex items-center gap-3 text-meta text-text-3">
      <span className="h-px flex-1 bg-line" />
      {children}
      <span className="h-px flex-1 bg-line" />
    </div>
  );
}

function Downloads() {
  const t = useT();
  const language = useLanguage();
  const release = Route.useLoaderData();
  const formatReleaseDate = (iso: string) =>
    formatDate(language, new Date(iso), {
      dateStyle: "long",
      timeZone: "UTC",
    });
  const detected = useDesktopPlatform();
  const preferred = detected ?? "macos-universal";
  const primary = release?.platforms[preferred];
  const mac = release?.platforms["macos-universal"];
  const origin = release?.origin;
  const installer = primary && origin ? installers[preferred] : null;
  const otherBuilds = (Object.keys(platforms) as Platform[])
    .filter((platform) => !primary || platform !== preferred)
    .flatMap((platform) => {
      const file = release?.platforms[platform];
      return file ? [{ platform, ...file }] : [];
    });
  const { name, detail, archive } = platforms[preferred];
  const macHelp = mac && (
    <MacDownloadHelp
      preferred={preferred === "macos-universal"}
      command={origin && macCommand(origin, language)}
    />
  );

  return (
    <main className="relative flex min-h-dvh flex-col items-center overflow-hidden px-4 pt-[calc(var(--safe-top)+16px)] pb-[calc(var(--safe-bottom)+40px)]">
      {/* Chrome needs darkness around it: a soft shade behind icon and sheet. */}
      <div
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 [background:var(--vignette-wide)]"
      />
      <Link
        to="/"
        className="press relative -ml-1 flex h-9 items-center self-start rounded-full px-3.5 text-meta font-medium text-text-2 outline-none hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid sm:ml-2"
      >
        {t("webAccess.desktopBackToZack")}
      </Link>

      <div className="relative my-auto flex w-full max-w-[560px] flex-col pt-7 pb-4">
        <header className="flex items-center gap-7 self-center max-sm:gap-5">
          <div className="relative size-[124px] shrink-0 max-sm:size-[92px]">
            {/* The icon lights the glass around it. */}
            <img
              aria-hidden="true"
              alt=""
              src="/brand/app-icon.webp"
              className="absolute inset-0 size-full translate-y-5 scale-[1.2] opacity-75 blur-[34px] saturate-150"
            />
            <img
              alt=""
              src="/brand/app-icon.webp"
              width={124}
              height={124}
              className="relative size-full drop-shadow-[0_16px_26px_rgb(0_0_10/0.6)]"
            />
          </div>
          <div className="min-w-0">
            <img
              alt="Zack"
              src="/brand/wordmark-chrome.webp"
              width={256}
              height={60}
              className="h-[60px] w-auto max-sm:h-[46px]"
            />
            <h1 className="mt-3.5 text-[26px] leading-[30px] font-semibold tracking-[-0.025em] max-sm:mt-2.5 max-sm:text-[22px] max-sm:leading-[26px]">
              {t("shell.desktopApp")}
            </h1>
          </div>
        </header>
        {/* Phones cannot be told apart from an unknown computer; say it once. */}
        <p className="mt-5 text-center text-meta text-text-2 sm:hidden">
          {t("webAccess.desktopMobileHint")}
        </p>

        <p className="mt-5 text-center text-meta text-text-2">
          {t("webAccess.desktopUpgradeNote")}
        </p>

        {release && (primary || otherBuilds.length) ? (
          <>
            {primary && (
              <section
                aria-labelledby="download-primary"
                className="glass-sheet rim relative mt-8 flex w-full flex-col rounded-[30px] p-8 max-sm:mt-7 max-sm:p-6"
              >
                <p className="mb-1.5 flex items-center gap-2 text-meta font-medium text-text-2">
                  {detected && (
                    <span className="size-2 rounded-full bg-strom shadow-[0_0_10px_var(--color-strom)]" />
                  )}
                  {detected && t("webAccess.desktopYourSystem")}
                  {name}, {t(detail)}
                </p>
                <h2
                  id="download-primary"
                  className="text-panel font-semibold tracking-[-0.02em]"
                >
                  {installer
                    ? t(installer.title)
                    : t("webAccess.desktopForPlatform", { name })}
                </h2>
                <p className="tabular mt-1 text-meta text-text-2">
                  {t("webAccess.desktopVersionDate", {
                    version: primary.version,
                    date: formatReleaseDate(primary.date),
                  })}
                </p>
                {installer && origin ? (
                  <>
                    <InstallerCommand
                      shell={t(installer.shell)}
                      prompt={installer.prompt}
                      command={installer.command(origin, language)}
                    />
                    <Divider>{t("webAccess.desktopOrArchive")}</Divider>
                    <ButtonLink href={primary.url} size="lg">
                      <IconDownload size={18} />
                      {t("webAccess.desktopDownloadArchive", { archive })}
                      <span className="tabular font-medium text-text-2">
                        {megabytes(primary.size)}
                      </span>
                    </ButtonLink>
                  </>
                ) : (
                  <ButtonLink
                    href={primary.url}
                    size="lg"
                    variant="primary"
                    className="mt-5"
                  >
                    <IconDownload size={18} />
                    {t("webAccess.desktopDownloadFor", { name })}
                    <span className="tabular font-medium opacity-70">
                      {megabytes(primary.size)}
                    </span>
                  </ButtonLink>
                )}
                <div className="mt-4 empty:hidden">
                  {preferred === "macos-universal" ? (
                    macHelp
                  ) : (
                    <ArchiveHelp platform={preferred} />
                  )}
                </div>
              </section>
            )}

            {otherBuilds.length > 0 && (
              <section
                aria-labelledby="download-others"
                className="mt-7 w-full"
              >
                <h2
                  id="download-others"
                  className="px-1 pb-2.5 text-eyebrow font-semibold text-text-2"
                >
                  {primary
                    ? t("webAccess.desktopOtherSystems")
                    : t("webAccess.desktopDownloads")}
                </h2>
                <ul className="grid gap-2.5 sm:grid-cols-2">
                  {otherBuilds.map(({ platform, url, size, version, date }) => (
                    <li key={platform}>
                      <a
                        href={url}
                        className="glass-tile press flex items-center gap-3 rounded-[18px] py-3.5 pr-4 pl-[18px] outline-none transition-[background-color] duration-150 hover-fine:bg-control focus-visible:outline-solid"
                      >
                        <span className="min-w-0 flex-1">
                          <span className="block text-title font-semibold">
                            {platforms[platform].name}
                          </span>
                          <span className="tabular block text-meta text-text-2">
                            {t("webAccess.desktopVersionDate", {
                              version,
                              date: formatReleaseDate(date),
                            })}
                          </span>
                          <span className="tabular block text-meta text-text-2">
                            {t(platforms[platform].detail)} · {megabytes(size)}
                          </span>
                        </span>
                        <span className="grid size-9 shrink-0 place-items-center rounded-full bg-fill-2 text-text">
                          <IconDownload size={17} />
                        </span>
                      </a>
                    </li>
                  ))}
                </ul>
                {preferred !== "macos-universal" && macHelp && (
                  <div className="glass-tile mt-2.5 rounded-[18px] px-[18px] py-2.5">
                    {macHelp}
                  </div>
                )}
              </section>
            )}
          </>
        ) : (
          <p className="glass-tile mt-8 w-full rounded-[18px] px-5 py-4 text-center text-body text-text-2">
            {t("webAccess.desktopNoRelease")}
          </p>
        )}
      </div>
    </main>
  );
}
