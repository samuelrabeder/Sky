import { insecureTransportMessage } from "../lib/providerForm";
import { capabilityBadges, providerBadge } from "../lib/providers";
import type { ModelCapabilities, ProviderInfo } from "../lib/types";

const chip =
  "inline-flex items-center rounded-full px-1.5 py-px text-[10px] leading-4 font-medium whitespace-nowrap";

/** Marks a provider whose messages leave this machine: "Cloud" (hosted) or "Network" (other). */
export function RemoteBadge({ label, title }: { label: "Cloud" | "Network"; title: string }) {
  return (
    <span
      title={title}
      className={`${chip} bg-warn-soft text-warn`}
    >
      {label}
    </span>
  );
}

/** Visible warning that traffic to `host` is not encrypted (plain http to another machine). */
export function InsecureTransportWarning({ host, className = "" }: { host: string | null; className?: string }) {
  return (
    <p
      role="status"
      className={`selectable text-[11px] leading-relaxed break-words text-warn ${className}`}
    >
      <span aria-hidden="true">⚠ </span>
      {insecureTransportMessage(host)}
    </p>
  );
}

/** The badge for a provider entry; nothing for local providers. */
export function ProviderBadge({ provider }: { provider: Pick<ProviderInfo, "kind" | "endpoint"> & { preset?: string } }) {
  const badge = providerBadge(provider);
  return badge ? <RemoteBadge label={badge.label} title={badge.title} /> : null;
}

/** What the server says a model can do. Unknown values render nothing. */
export function CapabilityBadges({ capabilities }: { capabilities: ModelCapabilities | null | undefined }) {
  const badges = capabilityBadges(capabilities);
  if (badges.length === 0) return null;
  return (
    <ul aria-label="Capabilities" className="flex flex-wrap gap-1">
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
