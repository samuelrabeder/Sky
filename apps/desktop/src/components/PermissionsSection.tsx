import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { errorMessage, isTauri, permissionsApi } from "../lib/api";
import {
  MODE_LABEL,
  RISK_LABEL,
  capabilityDescription,
  capabilityLabel,
  defaultMode,
  describeScope,
  reasonLabel,
  scopedPolicies,
  type AuditEntry,
  type Capability,
  type CapabilityInfo,
  type Mode,
  type PermissionOverview,
} from "../lib/permissions";
import { stopState } from "../lib/stopState";

const small =
  "rounded-md px-2 py-0.5 text-[11px] font-medium bg-sunken hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-50";
const select =
  "rounded-md border border-line bg-surface px-1.5 py-0.5 text-[11px] focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none";

const RISK_CLASS: Record<string, string> = {
  low: "text-muted",
  medium: "text-muted",
  high: "text-warn",
  critical: "text-danger",
};

export function PermissionsSection() {
  const [overview, setOverview] = useState<PermissionOverview | null>(null);
  const [audit, setAudit] = useState<AuditEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const stopped = useSyncExternalStore(stopState.subscribe, stopState.get);

  const run = useCallback(async (action: () => Promise<PermissionOverview | null>) => {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      if (next) {
        setOverview(next);
        stopState.set(next.stopped);
      }
    } catch (err) {
      setError(errorMessage(err));
      // Show what is actually stored after a failure.
      permissionsApi.overview().then(setOverview, () => undefined);
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    permissionsApi.overview().then(setOverview, (err: unknown) => setError(errorMessage(err)));
  }, []);

  const loadAudit = () => {
    permissionsApi.audit(100).then(setAudit, (err: unknown) => setError(errorMessage(err)));
  };

  if (!isTauri()) {
    return <p className="text-[12px] text-muted">Permissions are only available in the desktop app.</p>;
  }
  if (!overview) {
    return error ? (
      <p role="alert" className="text-[12px] text-danger">
        {error}
      </p>
    ) : null;
  }

  const setDefault = (c: CapabilityInfo, value: string) => {
    if (value === "ask") void run(() => permissionsApi.revoke(c.id, "*"));
    else void run(() => permissionsApi.set(c.id, "*", value as Mode));
  };
  const groups = scopedPolicies(
    overview.policies,
    overview.capabilities.map((c) => c.id),
  );
  const rememberable = (id: Capability) => overview.capabilities.find((c) => c.id === id)?.rememberable ?? false;

  return (
    <div className="flex flex-col gap-4 text-[12px]">
      <section aria-labelledby="perm-stop" className="flex flex-col gap-1.5">
        <h2 id="perm-stop" className="font-semibold">
          Emergency stop
        </h2>
        <p className="text-muted">
          Stops running chats and downloads and refuses every action that needs permission until you resume. Also in the
          tray menu.
        </p>
        <div>
          {stopped ? (
            <button type="button" className={small} disabled={busy} onClick={() => void run(permissionsApi.resume)}>
              Resume
            </button>
          ) : (
            <button
              type="button"
              disabled={busy}
              onClick={() => void run(permissionsApi.emergencyStop)}
              className="rounded-md bg-danger px-2.5 py-1 text-[12px] font-medium text-surface hover:opacity-85 focus-visible:ring-2 focus-visible:ring-danger/60 focus-visible:outline-none disabled:opacity-50"
            >
              Emergency stop
            </button>
          )}
        </div>
      </section>

      <section aria-labelledby="perm-defaults" className="flex flex-col gap-1.5">
        <h2 id="perm-defaults" className="font-semibold">
          What Sky may do
        </h2>
        <p className="text-muted">
          Sky asks before each of these by default. When it asks you can allow once, for this session or always, or
          deny. Critical actions are confirmed every time.
        </p>
        <ul className="flex flex-col divide-y divide-line">
          {overview.capabilities.map((c) => {
            const current = defaultMode(overview.policies, c.id);
            const id = `perm-default-${c.id}`;
            return (
              <li key={c.id} className="flex items-center gap-2 py-1.5">
                <div className="min-w-0 flex-1">
                  <label htmlFor={id} className="font-medium">
                    {capabilityLabel(c.id)}
                  </label>
                  <p className="text-[11px] text-muted">
                    {capabilityDescription(c.id)} <span className={RISK_CLASS[c.risk]}>{RISK_LABEL[c.risk]}</span>
                  </p>
                </div>
                <select
                  id={id}
                  className={select}
                  value={current}
                  disabled={busy}
                  onChange={(e) => setDefault(c, e.target.value)}
                >
                  <option value="ask">Ask</option>
                  {current === "allowSession" && <option value="allowSession">{MODE_LABEL.allowSession}</option>}
                  {c.rememberable && <option value="allowAlways">Always allow</option>}
                  <option value="denyAlways">Always deny</option>
                </select>
              </li>
            );
          })}
        </ul>
      </section>

      <section aria-labelledby="perm-specific" className="flex flex-col gap-1.5">
        <h2 id="perm-specific" className="font-semibold">
          Specific permissions
        </h2>
        {groups.length === 0 ? (
          <p className="text-muted">
            None yet. Answers you give with "for this session" or "always" appear here.
          </p>
        ) : (
          <ul className="flex flex-col gap-2">
            {groups.map((g) => (
              <li key={g.capability}>
                <p className="font-medium">{capabilityLabel(g.capability)}</p>
                <ul className="mt-0.5 flex flex-col gap-1">
                  {g.entries.map((p) => (
                    <li key={p.scope} className="flex items-center gap-2">
                      <span className="selectable min-w-0 flex-1 truncate" title={describeScope(p.scope)}>
                        {describeScope(p.scope)}
                      </span>
                      <select
                        aria-label={`Permission for ${describeScope(p.scope)}`}
                        className={select}
                        value={p.mode}
                        disabled={busy}
                        onChange={(e) =>
                          void run(() => permissionsApi.set(p.capability, p.scope, e.target.value as Mode))
                        }
                      >
                        {p.mode === "allowSession" && <option value="allowSession">{MODE_LABEL.allowSession}</option>}
                        {rememberable(p.capability) && <option value="allowAlways">{MODE_LABEL.allowAlways}</option>}
                        <option value="askAlways">{MODE_LABEL.askAlways}</option>
                        <option value="denyAlways">{MODE_LABEL.denyAlways}</option>
                      </select>
                      <button
                        type="button"
                        className={small}
                        disabled={busy}
                        onClick={() => void run(() => permissionsApi.revoke(p.capability, p.scope))}
                      >
                        Revoke
                      </button>
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
        )}
        <div className="flex flex-wrap gap-1.5">
          <button type="button" className={small} disabled={busy} onClick={() => void run(permissionsApi.revokeAll)}>
            Revoke all allowed
          </button>
          <button type="button" className={small} disabled={busy} onClick={() => void run(permissionsApi.reset)}>
            Reset all permissions
          </button>
        </div>
      </section>

      <section aria-labelledby="perm-audit" className="flex flex-col gap-1.5">
        <h2 id="perm-audit" className="font-semibold">
          Recent decisions
        </h2>
        <p className="text-muted">
          Stored on this device only: what was asked, for which app, file or server, and the outcome. Never the content.
        </p>
        <div className="flex gap-1.5">
          <button type="button" className={small} onClick={loadAudit}>
            {audit ? "Refresh" : "Show"}
          </button>
          <button
            type="button"
            className={small}
            onClick={() => {
              permissionsApi.clearAudit().then(
                () => setAudit([]),
                (err: unknown) => setError(errorMessage(err)),
              );
            }}
          >
            Clear
          </button>
        </div>
        {audit && audit.length === 0 && <p className="text-muted">No decisions recorded.</p>}
        {audit && audit.length > 0 && (
          <ul className="selectable flex flex-col gap-0.5 text-[11px]">
            {audit.map((e, i) => (
              <li key={`${e.atMs}-${i}`} className={e.allowed ? "" : "text-danger"}>
                {new Date(e.atMs).toLocaleString()} · {capabilityLabel(e.capability)} · {describeScope(e.scope)} ·{" "}
                {reasonLabel(e.reason)}
                {e.tainted ? " · influenced by untrusted content" : ""}
              </li>
            ))}
          </ul>
        )}
      </section>

      {error && (
        <p role="alert" className="text-[12px] text-danger">
          {error}
        </p>
      )}
    </div>
  );
}
