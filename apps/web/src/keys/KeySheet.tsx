import { useQuery, useQueryClient } from "@tanstack/react-query";
import { fieldLimits } from "@zack/core/text-limits";
import { type FormEvent, type ReactNode, useState } from "react";
import { type Language, type Translate, useLanguage, useT } from "../i18n";
import { errorText, op, opQuery } from "../lib/api";
import { Toggle } from "../settings/Toggle";
import { useMe } from "../shell/data";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dialog, Sheet, SheetClose } from "../ui/Dialog";
import { FieldMessage, field, Input } from "../ui/Input";
import { IconClose, IconPlus } from "../ui/icons";
import { Menu, type MenuEntry } from "../ui/Menu";
import { toast } from "../ui/Toast";
import {
  accessWords,
  ago,
  type Bundle,
  bundleLabel,
  grantee,
  type KeyRow,
  listNames,
  type Overview,
  overviewQuery,
  personName,
  roleLabel,
  until,
} from "./model";
import { Reveal } from "./Reveal";

function useRefresh() {
  const client = useQueryClient();
  return () => client.invalidateQueries({ queryKey: ["op"] });
}

/** "Wechsle beim Anbieter: X" after something that ends access. */
function rotateHint(names: string[], t: Translate, language: Language) {
  return names.length
    ? t("webKeys.rotateProvider", { names: listNames(names, language) })
    : t("webKeys.nothingRetrieved");
}

function SheetBar({ title, mono }: { title: string; mono?: boolean }) {
  const t = useT();
  return (
    <div className="flex h-[60px] shrink-0 items-center justify-between gap-3 px-6 max-sm:h-14">
      <h2
        className={cx(
          "min-w-0 text-panel font-semibold [overflow-wrap:anywhere]",
          mono && "font-mono text-[19px]",
        )}
      >
        {title}
      </h2>
      <SheetClose
        render={
          <Button
            variant="ghost"
            square
            aria-label={t("common.close")}
            icon={<IconClose />}
          />
        }
      />
    </div>
  );
}

function Section({
  title,
  children,
  hint,
}: {
  title: string;
  children: ReactNode;
  hint?: ReactNode;
}) {
  return (
    <section className="flex flex-col gap-2 border-t border-line px-6 py-5">
      <h3 className="text-eyebrow font-semibold text-text-2">{title}</h3>
      {hint && <p className="-mt-1 text-meta text-text-3">{hint}</p>}
      {children}
    </section>
  );
}

/** One key: its value, who may use it, live grants, older values, delete. */
export function KeySheet({
  overview,
  bundle,
  entry,
  onClose,
  onOpenBundle,
  onMoved,
}: {
  overview: Overview;
  bundle?: Bundle;
  entry?: KeyRow;
  onClose: () => void;
  onOpenBundle: (bundle: string) => void;
  onMoved: (name: string, bundle: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const me = useMe();
  const open = !!bundle && !!entry;
  return (
    <Sheet
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={
        entry
          ? t("webKeys.schluessel", { name: entry.name })
          : t("webKeys.schluessel2")
      }
      scope="modal"
    >
      {bundle && entry && (
        <>
          <SheetBar title={entry.name} mono />
          <div className="scroll-fade flex-1 overflow-y-auto overscroll-contain pb-8">
            <p className="-mt-1 px-6 pb-4 text-meta text-text-2">
              <button
                type="button"
                className="rounded-[6px] underline decoration-line-strong underline-offset-4 outline-none hover-fine:text-text focus-visible:outline-solid"
                onClick={() => onOpenBundle(bundle.name)}
              >
                {bundle.personal
                  ? t("webKeys.nurFuerDich")
                  : t("webKeys.sammlung2", { name: bundle.name })}
              </button>
              {entry.version > 0 && entry.changedAt && (
                <span suppressHydrationWarning>
                  {" "}
                  {t(
                    entry.version > 1
                      ? "webKeys.valueChanged"
                      : "webKeys.valueSaved",
                    {
                      when: ago(entry.changedAt, language),
                    },
                  )}
                </span>
              )}
              {entry.services.length > 0 && (
                <span>
                  {" "}
                  {t("webKeys.auch", {
                    join: entry.services
                      .map((service) => t("webKeys.quotedAlias", { service }))
                      .join(", "),
                  })}
                </span>
              )}
            </p>
            <Section title={t("webKeys.wert")}>
              {bundle.usable ? (
                <Reveal
                  key={`${bundle.name}/${entry.name}`}
                  name={entry.name}
                  bundle={bundle.name}
                />
              ) : (
                <p className="text-body text-text-2">
                  {bundle.alwaysAsk
                    ? t("webKeys.fuerDieseSammlungFragt", {
                        name: bundle.owner.name,
                      })
                    : t("webKeys.duHastKeinenDauerzugriff", {
                        name: bundle.owner.name,
                      })}
                </p>
              )}
            </Section>
            {bundle.mine && (
              <NewValue key={entry.name} name={entry.name} bundle={bundle} />
            )}
            <Section
              title={t("webKeys.werIhnNutzenDarf")}
              hint={
                bundle.personal
                  ? t("webKeys.nurDuDeineAgents")
                  : t("webKeys.giltFuerInAgents", {
                      value: t("webKeys.appliesToKeys", {
                        count: bundle.keys.length,
                      }),
                      name: bundle.name,
                    })
              }
            >
              {!bundle.personal && (
                <Access bundle={bundle} overview={overview} me={me.id} />
              )}
            </Section>
            <Grants
              bundle={bundle}
              grants={bundle.grants.filter((g) => g.names.includes(entry.name))}
              me={me.id}
              targets={overview.extensionTargets}
            />
            {bundle.mine && <Versions bundle={bundle} entry={entry} />}
            {bundle.mine && (
              <Manage
                overview={overview}
                bundle={bundle}
                entry={entry}
                onGone={onClose}
                onMoved={onMoved}
              />
            )}
          </div>
        </>
      )}
    </Sheet>
  );
}

/** A new value replaces the current one; the old one stays as a version. */
function NewValue({ name, bundle }: { name: string; bundle: Bundle }) {
  const t = useT();
  const refresh = useRefresh();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [filled, setFilled] = useState(false);
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    const input = form.elements.namedItem("value") as HTMLInputElement;
    if (!input.value || busy) return;
    setBusy(true);
    setError(null);
    try {
      // Sent straight from the field, never kept in React state or a cache.
      const saved = await op("key.set", {
        name,
        bundle: bundle.name,
        credential: input.value,
      });
      input.value = "";
      setFilled(false);
      toast(
        "version" in saved
          ? t("webKeys.neuerWertFuerGespeichert", { name })
          : t("webKeys.keySaved", { name }),
      );
      void refresh();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Section
      title={t("webKeys.neuerWert")}
      hint={t("webKeys.zumWechselnNachdemDu")}
    >
      <form onSubmit={submit} className="flex flex-col">
        <div className="flex items-center gap-2 max-sm:flex-wrap">
          <Input
            name="value"
            type="password"
            autoComplete="new-password"
            spellCheck={false}
            aria-label={t("webKeys.neuerWertFuer", { name })}
            placeholder={t("webKeys.wertEinfuegen")}
            maxLength={fieldLimits.credential}
            onChange={(event) => {
              setFilled(!!event.target.value);
              setError(null);
            }}
            className="min-w-0 flex-1 font-mono text-[14px] pointer-coarse:text-base max-sm:basis-full"
          />
          <Button type="submit" disabled={!filled || busy}>
            {t("settings.save")}
          </Button>
        </div>
        <FieldMessage>{error}</FieldMessage>
      </form>
    </Section>
  );
}

/** Live grants on a key: who, which names, until when; end one early. */
function Grants({
  bundle,
  grants,
  me,
  targets,
}: {
  bundle: Bundle;
  grants: Bundle["grants"];
  targets: Overview["extensionTargets"];
  me: string;
}) {
  const language = useLanguage();
  const t = useT();
  const refresh = useRefresh();
  const [busy, setBusy] = useState<string | null>(null);
  return (
    <Section
      title={t("webKeys.freigaben")}
      hint={t("webKeys.werDenSchluesselGerade")}
    >
      {grants.length ? (
        <ul className="flex flex-col">
          {grants.map((grant) => (
            <li
              key={grant.id}
              className="flex min-h-11 items-center gap-3 py-1 max-sm:flex-wrap"
            >
              <span className="min-w-0 flex-1 text-body text-text">
                {grantee(grant, me, language)}
                {" · "}
                {grant.machine
                  ? t(
                      grant.connectionId
                        ? "keyExtensions.verifiedInstallation"
                        : "keyExtensions.reportedMachine",
                      { machine: grant.machine },
                    )
                  : t("keyExtensions.anyMachine")}
                <span
                  className="block text-meta text-text-3"
                  suppressHydrationWarning
                >
                  {t("webKeys.bis", {
                    listNames: listNames(grant.names, language),
                  })}{" "}
                  {until(grant.until ?? "", undefined, language)}
                  {grant.fetched.length
                    ? t("webKeys.abgerufen", {
                        listNames: listNames(grant.fetched, language),
                      })
                    : t("webKeys.nochNichtAbgerufen")}
                  {grant.automatic && t("webKeys.nachRegelOhneNachfrage")}
                </span>
              </span>
              {grant.canExtend && (
                <Menu
                  trigger={
                    <Button size="sm" disabled={busy === grant.id}>
                      {t("keyExtensions.alsoFor")}
                    </Button>
                  }
                  items={[
                    ...targets
                      .filter(({ id }) =>
                        grant.extensionTargetIds?.includes(id),
                      )
                      .map(({ id: connection, handle, machine }) => ({
                        id: connection,
                        label: t("keyExtensions.agentOnMachine", {
                          agent: handle,
                          machine,
                        }),
                        onSelect: async () => {
                          setBusy(grant.id);
                          try {
                            await op("key.extend", {
                              id: grant.id,
                              connection,
                            });
                            toast(t("keyExtensions.extended"));
                            void refresh();
                          } catch (error) {
                            toast.error(errorText(error));
                          } finally {
                            setBusy(null);
                          }
                        },
                      })),
                    {
                      label: t("keyExtensions.unknownMachine"),
                      disabled: true,
                      onSelect: () => {},
                    },
                  ]}
                />
              )}
              {(bundle.mine || grant.person.id === me) && (
                <Button
                  size="sm"
                  disabled={busy === grant.id}
                  onClick={async () => {
                    setBusy(grant.id);
                    try {
                      const ended = await op("key.end", { id: grant.id });
                      toast(
                        t("webKeys.freigabeFuerBeendet", {
                          grantee: grantee(grant, me, language),
                          rotateHint: rotateHint(ended.rotate, t, language),
                        }),
                      );
                      void refresh();
                    } catch (error) {
                      toast.error(errorText(error));
                    } finally {
                      setBusy(null);
                    }
                  }}
                >
                  {t("webKeys.beenden")}
                </Button>
              )}
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-body text-text-3">
          {t("webKeys.geradeHatNiemandEine")}
        </p>
      )}
    </Section>
  );
}

/** Standing access: the responsible person, people, roles and groups. */
function Access({
  bundle,
  overview,
  me,
}: {
  bundle: Bundle;
  overview: Overview;
  me: string;
}) {
  const language = useLanguage();
  const t = useT();
  const refresh = useRefresh();
  const [busy, setBusy] = useState(false);
  const run = async (action: () => Promise<string>) => {
    setBusy(true);
    try {
      toast(await action());
      void refresh();
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setBusy(false);
    }
  };
  const revoke = (
    label: string,
    who: { person?: string; role?: "member" | "owner"; group?: string },
  ) =>
    run(async () => {
      const result = await op("key.revoke", { bundle: bundle.name, ...who });
      const still = result.remainingAccess.filter((p) => p.via.length);
      return t("webKeys.collectionAccessRevoked", {
        label,
        bundle: bundle.name,
        remaining: still.length
          ? t("webKeys.remainingCollectionAccess", {
              people: still.map((p) => `@${p.person}`).join(", "),
            })
          : "",
        rotate: rotateHint(result.rotate, t, language),
      });
    });
  const grant = (
    label: string,
    who: { person?: string; role?: "member" | "owner"; group?: string },
  ) =>
    run(async () => {
      await op("key.grant", { bundle: bundle.name, ...who });
      return t("webKeys.canUseCollection", { label, bundle: bundle.name });
    });
  const rows: {
    key: string;
    label: string;
    note?: string;
    remove?: () => void;
  }[] = [
    {
      key: "owner",
      label: personName(bundle.owner, me, language),
      note: t("webKeys.responsible"),
    },
    ...bundle.access.people
      .filter((p) => p.id !== bundle.owner.id)
      .map((p) => ({
        key: p.id,
        label: personName(p, me, language),
        remove: () => revoke(p.name || `@${p.handle}`, { person: p.handle }),
      })),
    ...bundle.access.roles.map((role) => ({
      key: `role:${role}`,
      label: roleLabel(role, language),
      remove: () =>
        revoke(roleLabel(role, language), {
          role: role as "member" | "owner",
        }),
    })),
    ...bundle.access.groups.map((group) => ({
      key: `group:${group}`,
      label: t("webKeys.gruppe", { group }),
      note: overview.groups
        .find((g) => g.name === group)
        ?.members.map((h) => `@${h}`)
        .join(", "),
      remove: () => revoke(t("webKeys.gruppe", { group }), { group }),
    })),
  ];
  const options: MenuEntry[] = [
    ...overview.people
      .filter(
        (p) =>
          p.id !== bundle.owner.id &&
          !bundle.access.people.some((x) => x.id === p.id),
      )
      .map((p) => ({
        label: p.name || `@${p.handle}`,
        onSelect: () =>
          void grant(p.name || `@${p.handle}`, { person: p.handle }),
      })),
    ...(["member", "owner"] as const)
      .filter((role) => !bundle.access.roles.includes(role))
      .map((role) => ({
        label: roleLabel(role, language),
        onSelect: () => void grant(roleLabel(role, language), { role }),
      })),
    ...overview.groups
      .filter((g) => !bundle.access.groups.includes(g.name))
      .map((g) => ({
        label: t("webKeys.gruppe2", { name: g.name }),
        onSelect: () =>
          void grant(t("webKeys.gruppe2", { name: g.name }), { group: g.name }),
      })),
  ];
  return (
    <div className="flex flex-col">
      <ul className="flex flex-col">
        {rows.map((row) => (
          <li key={row.key} className="flex min-h-10 items-center gap-3">
            <span className="min-w-0 flex-1 truncate text-body text-text">
              {row.label}
              {row.note && (
                <span className="text-meta text-text-3"> · {row.note}</span>
              )}
            </span>
            {bundle.mine && row.remove && (
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                onClick={row.remove}
                aria-label={t("webKeys.denZugriffEntziehen", {
                  label: row.label,
                })}
              >
                {t("webKeys.entziehen")}
              </Button>
            )}
          </li>
        ))}
      </ul>
      {bundle.mine && options.length > 0 && (
        <Menu
          label={t("webKeys.zugriffGeben")}
          align="start"
          items={options}
          trigger={
            <button
              type="button"
              disabled={busy}
              className="press mt-1 flex h-9 items-center gap-2.5 self-start rounded-full px-2 pr-3 text-meta font-medium text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-1 hover-fine:text-text focus-visible:outline-solid"
            >
              <IconPlus size={14} />
              {t("webKeys.zugriffGeben")}
            </button>
          }
        />
      )}
      {!bundle.mine && (
        <p className="pt-1 text-meta text-text-3">
          {t("webKeys.aendernKannDas", { name: bundle.owner.name })}
        </p>
      )}
    </div>
  );
}

/** The retained older values; one comes back as the newest version. */
function Versions({ bundle, entry }: { bundle: Bundle; entry: KeyRow }) {
  const language = useLanguage();
  const t = useT();
  const refresh = useRefresh();
  const { data } = useQuery(
    opQuery("key.versions", { name: entry.name, bundle: bundle.name }),
  );
  const older = (data ?? []).filter((v) => v.version !== entry.version);
  if (!older.length) return null;
  return (
    <Section
      title={t("webKeys.fruehereWerte")}
      hint={t("webKeys.fallsEinNeuerWert")}
    >
      <ul className="flex flex-col">
        {older.map((version) => (
          <li
            key={version.version}
            className="flex min-h-10 items-center gap-3"
          >
            <span
              className="min-w-0 flex-1 text-body text-text-2"
              suppressHydrationWarning
            >
              {t("webKeys.version", { version: version.version })}{" "}
              {ago(version.createdAt, language)}
            </span>
            <Button
              size="sm"
              variant="ghost"
              onClick={async () => {
                try {
                  await op("key.restore", {
                    name: entry.name,
                    bundle: bundle.name,
                    version: version.version,
                  });
                  toast(
                    t("webKeys.versionVonGiltWieder", {
                      version: version.version,
                      name: entry.name,
                    }),
                  );
                  void refresh();
                } catch (error) {
                  toast.error(errorText(error));
                }
              }}
            >
              {t("webKeys.zurueckholen")}
            </Button>
          </li>
        ))}
      </ul>
    </Section>
  );
}

/** Move to another of my bundles, or delete after a confirmation that names the loss. */
function Manage({
  overview,
  bundle,
  entry,
  onGone,
  onMoved,
}: {
  overview: Overview;
  bundle: Bundle;
  entry: KeyRow;
  onGone: () => void;
  onMoved: (name: string, bundle: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const refresh = useRefresh();
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const targets = overview.bundles.filter(
    (b) =>
      b.mine &&
      b.name !== bundle.name &&
      !b.keys.some((k) => k.name === entry.name),
  );
  const versions = entry.version ? Math.min(entry.version, 3) : 0;
  const grants = bundle.grants.filter((g) => g.names.includes(entry.name));
  return (
    <section className="flex flex-wrap items-center gap-2 border-t border-line px-6 py-5">
      {targets.length > 0 && (
        <label className="flex min-w-0 flex-1 items-center gap-2 text-meta text-text-2 max-sm:basis-full">
          {t("webKeys.verschiebenNach")}
          <select
            className={cx(
              field,
              "select-field h-9 min-w-0 flex-1 rounded-[12px] text-meta",
            )}
            value=""
            disabled={busy}
            onChange={async (event) => {
              const to = event.target.value;
              if (!to) return;
              setBusy(true);
              try {
                await op("key.move", {
                  name: entry.name,
                  bundle: bundle.name,
                  to,
                });
                toast(
                  t("webKeys.liegtJetztIn", {
                    name: entry.name,
                    bundleLabel: bundleLabel(
                      overview.bundles.find((b) => b.name === to) ?? {
                        name: to,
                        personal: false,
                      },
                      language,
                    ),
                  }),
                );
                await refresh();
                onMoved(entry.name, to);
              } catch (error) {
                toast.error(errorText(error));
              } finally {
                setBusy(false);
              }
            }}
          >
            <option value="">{t("webKeys.sammlungWaehlen")}</option>
            {targets.map((b) => (
              <option key={b.name} value={b.name}>
                {bundleLabel(b, language)}
              </option>
            ))}
          </select>
        </label>
      )}
      <Button
        variant="ghost"
        className="ml-auto text-glut-ink"
        onClick={() => setConfirming(true)}
      >
        {t("webKeys.loeschen")}
      </Button>
      <Dialog
        open={confirming}
        onOpenChange={setConfirming}
        title={t("webKeys.loeschen2", { name: entry.name })}
      >
        <div className="flex flex-col gap-4 px-6 pt-3 pb-6">
          <ul className="list-disc pl-5 text-body text-text-2 marker:text-text-3">
            <li>
              {t("webKeys.derWertUnd")}{" "}
              {versions === 1
                ? t("webKeys.seineGespeicherteVersion")
                : t("webKeys.alleGespeichertenVersionen", { versions })}{" "}
              {t("webKeys.werdenEndgueltigGeloeschtZurueckholen")}
            </li>
            <li>
              {t("webKeys.agentsKoennenDanachNicht", {
                name: entry.name,
                value: grants.length
                  ? t("webKeys.auchNichtMitLaufender", {
                      join: grants.map((g) => `@${g.to.handle}`).join(", "),
                    })
                  : "",
              })}
            </li>
            <li>{t("webKeys.werDenWertSchon")}</li>
          </ul>
          <div className="flex flex-wrap justify-end gap-2">
            <Button variant="ghost" onClick={() => setConfirming(false)}>
              {t("webKeys.abbrechen")}
            </Button>
            <Button
              variant="danger"
              disabled={busy}
              onClick={async () => {
                setBusy(true);
                try {
                  await op("key.erase", {
                    name: entry.name,
                    bundle: bundle.name,
                  });
                  toast(t("webKeys.istGeloescht", { name: entry.name }));
                  setConfirming(false);
                  onGone();
                  void refresh();
                } catch (error) {
                  toast.error(errorText(error));
                } finally {
                  setBusy(false);
                }
              }}
            >
              {t("webKeys.endgueltigLoeschen", { name: entry.name })}
            </Button>
          </div>
        </div>
      </Dialog>
    </section>
  );
}

/** A bundle: what it is for, who may use it, whether its owner is always asked. */
export function BundleSheet({
  overview,
  bundle,
  onClose,
  onOpenKey,
}: {
  overview: Overview;
  bundle?: Bundle;
  onClose: () => void;
  onOpenKey: (bundle: string, name: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const me = useMe();
  return (
    <Sheet
      open={!!bundle}
      onOpenChange={(next) => !next && onClose()}
      title={bundle ? bundleLabel(bundle, language) : t("webKeys.sammlung")}
      scope="modal"
    >
      {bundle && (
        <>
          <SheetBar title={bundleLabel(bundle, language)} />
          <div className="scroll-fade flex-1 overflow-y-auto overscroll-contain pb-8">
            <p className="-mt-1 px-6 pb-4 text-meta text-text-2">
              {bundle.personal
                ? t("webKeys.deineEigenenSchluesselNiemand")
                : bundle.owner.id === me.id
                  ? t("webKeys.deineSammlung")
                  : t("webKeys.sammlungVon", {
                      personName: personName(bundle.owner, me.id, language),
                    })}
            </p>
            {!bundle.personal && (
              <Section title={t("webKeys.wofuer")}>
                {bundle.mine ? (
                  <Purpose key={bundle.name} bundle={bundle} />
                ) : (
                  <p className="text-body text-text-2">
                    {bundle.purpose || t("webKeys.keineBeschreibung")}
                  </p>
                )}
              </Section>
            )}
            {!bundle.personal && (
              <Section
                title={t("webKeys.werSieNutzenDarf")}
                hint={t("webKeys.nutzenDuerfenAgentsFragen", {
                  join: accessWords(bundle, me.id, language).join(", "),
                })}
              >
                <Access bundle={bundle} overview={overview} me={me.id} />
              </Section>
            )}
            {!bundle.personal && bundle.mine && <AlwaysAsk bundle={bundle} />}
            <Section title={t("webKeys.schluessel2")}>
              {bundle.keys.length ? (
                <ul className="flex flex-col">
                  {bundle.keys.map((k) => (
                    <li key={k.name}>
                      <button
                        type="button"
                        onClick={() => onOpenKey(bundle.name, k.name)}
                        className="flex min-h-10 w-full items-center rounded-[10px] px-2 -mx-2 text-left font-mono text-[14px] text-text outline-none hover-fine:bg-fill-1 focus-visible:outline-solid"
                      >
                        <span className="min-w-0 [overflow-wrap:anywhere]">
                          {k.name}
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="text-body text-text-3">{t("webKeys.nochLeer")}</p>
              )}
            </Section>
          </div>
        </>
      )}
    </Sheet>
  );
}

function Purpose({ bundle }: { bundle: Bundle }) {
  const t = useT();
  const refresh = useRefresh();
  const [text, setText] = useState(bundle.purpose);
  const [error, setError] = useState<string | null>(null);
  const save = async () => {
    if (text.trim() === bundle.purpose || !text.trim()) return;
    try {
      await op("key.update", { bundle: bundle.name, purpose: text.trim() });
      void refresh();
    } catch (failure) {
      setError(errorText(failure));
    }
  };
  return (
    <div className="flex flex-col">
      <Input
        value={text}
        maxLength={fieldLimits.keyPurpose}
        aria-label={t("webKeys.wofuerDieseSammlungIst")}
        onChange={(event) => {
          setText(event.target.value);
          setError(null);
        }}
        onBlur={() => void save()}
        onKeyDown={(event) => {
          if (event.key === "Enter") void save();
        }}
        className="pointer-coarse:text-base"
      />
      <FieldMessage>{error}</FieldMessage>
    </div>
  );
}

function AlwaysAsk({ bundle }: { bundle: Bundle }) {
  const t = useT();
  const refresh = useRefresh();
  const [busy, setBusy] = useState(false);
  return (
    <section className="border-t border-line px-6 py-3">
      <Toggle
        label={t("webKeys.immerFragen")}
        hint={t("webKeys.auchWerZugriffHat")}
        checked={bundle.alwaysAsk}
        busy={busy}
        onChange={async (alwaysAsk) => {
          setBusy(true);
          try {
            await op("key.update", { bundle: bundle.name, alwaysAsk });
            void refresh();
          } catch (error) {
            toast.error(errorText(error));
          } finally {
            setBusy(false);
          }
        }}
      />
    </section>
  );
}

export { overviewQuery };
