import { useT } from "../i18n";
import { insecureTransportMessage } from "../lib/providerForm";
import { capabilityBadges, providerBadge } from "../lib/providers";
import type { ModelCapabilities, ProviderInfo } from "../lib/types";

const chip =
  "inline-flex items-center rounded-full px-1.5 py-px text-[10px] leading-4 font-medium whitespace-nowrap";

/** Marks a provider whose messages leave this machine: "Cloud" (hosted) or "Network" (other). */
export function RemoteBadge({ kind, title }: { kind: "Cloud" | "Network"; title: string }) {
  const t = useT().chat.badges;
  return (
    <span
      title={title}
      className={`${chip} bg-warn-soft text-warn`}
    >
      {kind === "Cloud" ? t.cloud : t.network}
    </span>
  );
}

/** Visible warning that traffic to `host` is not encrypted (plain http to another machine). */
export function InsecureTransportWarning({ host, className = "" }: { host: string | null; className?: string }) {
  const t = useT();
  return (
    <p
      role="status"
      className={`selectable text-[11px] leading-relaxed break-words text-warn ${className}`}
    >
      <span aria-hidden="true">⚠ </span>
      {insecureTransportMessage(host, t.providers)}
    </p>
  );
}

/** The badge for a provider entry; nothing for local providers. */
export function ProviderBadge({ provider }: { provider: Pick<ProviderInfo, "kind" | "endpoint"> & { preset?: string } }) {
  const badge = providerBadge(provider, useT().providers);
  return badge ? <RemoteBadge kind={badge.label} title={badge.title} /> : null;
}

/** What the server says a model can do. Unknown values render nothing. */
export function CapabilityBadges({ capabilities }: { capabilities: ModelCapabilities | null | undefined }) {
  const t = useT();
  const badges = capabilityBadges(capabilities, t.providers);
  if (badges.length === 0) return null;
  return (
    <ul aria-label={t.chat.badges.capabilities} className="flex flex-wrap gap-1">
      {badges.map((b) => (
        <li
          key={b.key}
          title={b.title}
          className={`${chip} bg-sunken text-muted`}
        >
          {b.label}
        </li>
      ))}
    </ul>
  );
}
