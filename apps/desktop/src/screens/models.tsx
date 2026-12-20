import { useState } from "react";
import {
  Badge,
  Banner,
  Button,
  EmptyState,
  IconCheck,
  IconClose,
  IconDownload,
  IconPause,
  IconPlay,
  IconSearch,
  IconTrash,
  Modal,
  Progress,
  Spinner,
  TextField,
  cx,
} from "../ui";
import { PreviewNote, Section, StatusDot } from "./parts";
import type { DownloadVM, ModelVM, ProviderVM } from "./types";

const statusText = { available: "Running", unavailable: "Not running", checking: "Checking…" } as const;

/**
 * Providers: where messages go. A remote provider is always marked, keys are write-only (the
 * field never shows a stored key), and adding one needs an explicit consent that names the host.
 */
export function ProviderSettings({
  providers,
  onSaveKey,
  onRemoveKey,
  onAdd,
  onRetry,
}: {
  providers: ProviderVM[];
  onSaveKey: (id: string, key: string) => void;
  onRemoveKey: (id: string) => void;
  onAdd: (name: string, endpoint: string) => void;
  onRetry: (id: string) => void;
}) {
  const [editing, setEditing] = useState<string | null>(null);
  const [key, setKey] = useState("");
  const [consent, setConsent] = useState<{ name: string; endpoint: string } | null>(null);
  const [name, setName] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const endpointError = endpoint !== "" && !/^https?:\/\/[^\s/]+/i.test(endpoint) ? "Enter a full address such as https://api.example.com/v1." : null;
  const plainHttp = /^http:\/\//i.test(endpoint) && !/^http:\/\/(localhost|127\.0\.0\.1|\[::1\])/i.test(endpoint);

  return (
    <div className="sky-root h-full overflow-y-auto px-4">
      <Section title="Providers" description="Local providers keep everything on this computer. Remote providers receive your messages.">
        <ul className="flex flex-col divide-y divide-line rounded-lg border border-line">
          {providers.map((p) => (
            <li key={p.id} className="flex flex-col gap-2 px-3 py-2.5">
              <div className="flex items-center gap-2">
                <StatusDot state={p.status} label={statusText[p.status]} />
                <div className="min-w-0 flex-1">
                  <p className="flex items-center gap-1.5 text-sm font-medium">
                    <span className="truncate">{p.name}</span>
                    {p.kind === "remote" ? <Badge tone="warn">Cloud</Badge> : <Badge>Local</Badge>}
                  </p>
                  <p className="truncate text-2xs text-muted">
                    {p.endpoint} · {statusText[p.status]}
                  </p>
                </div>
                {p.status === "unavailable" && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      onRetry(p.id);
                    }}
                  >
                    Retry
                  </Button>
                )}
                {p.kind === "remote" && (
                  <Button
                    size="sm"
                    aria-expanded={editing === p.id}
                    onClick={() => {
                      setEditing(editing === p.id ? null : p.id);
                      setKey("");
                    }}
                  >
                    {p.hasKey ? "Change key" : "Add key"}
                  </Button>
                )}
              </div>
              {editing === p.id && (
                <div className="flex flex-col gap-2 rounded-md bg-sunken p-2.5">
                  <TextField
                    label={`API key for ${p.name}`}
                    type="password"
                    autoComplete="off"
                    spellCheck={false}
                    placeholder={p.hasKey ? "A key is stored. Enter a new one to replace it." : "Paste key"}
                    hint="Stored in the system keychain. Sky never shows it again."
                    value={key}
                    onChange={(e) => {
                      setKey(e.target.value);
                    }}
                  />
                  <div className="flex justify-between gap-2">
                    {p.hasKey ? (
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => {
                          onRemoveKey(p.id);
                          setEditing(null);
                        }}
                      >
                        Remove key
                      </Button>
                    ) : (
                      <span />
                    )}
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={key.trim() === ""}
                      onClick={() => {
                        onSaveKey(p.id, key.trim());
                        setEditing(null);
                        setKey("");
                      }}
                    >
                      Save key
                    </Button>
                  </div>
                </div>
              )}
            </li>
          ))}
        </ul>
      </Section>
      <Section title="Add a provider" description="Any OpenAI-compatible endpoint.">
        <TextField label="Name" value={name} placeholder="My server" onChange={(e) => { setName(e.target.value); }} />
        <TextField label="Address" value={endpoint} placeholder="https://api.example.com/v1" error={endpointError} onChange={(e) => { setEndpoint(e.target.value); }} />
        {plainHttp && !endpointError && (
          <Banner tone="warn" title="This address is not encrypted">
            Messages to another machine over plain http can be read on the network. API keys are refused over http.
          </Banner>
        )}
        <div className="flex justify-end">
          <Button
            variant="primary"
            disabled={name.trim() === "" || endpoint === "" || endpointError !== null}
            onClick={() => {
              setConsent({ name: name.trim(), endpoint });
            }}
          >
            Add provider
          </Button>
        </div>
      </Section>
      <Modal
        open={consent !== null}
        title={`Send messages to ${consent ? new URL(consent.endpoint).host : ""}?`}
        description="This provider is not on your computer."
        onClose={() => {
          setConsent(null);
        }}
        width="sm"
        footer={
          <>
            <Button
              onClick={() => {
                setConsent(null);
              }}
            >
              Cancel
            </Button>
            <Button
              variant="primary"
              onClick={() => {
                if (consent) onAdd(consent.name, consent.endpoint);
                setConsent(null);
                setName("");
                setEndpoint("");
              }}
            >
              Allow and add
            </Button>
          </>
        }
      >
        <p className="text-sm">When you pick this provider, your messages and attachments are sent to it. Sky shows a Cloud badge whenever that happens and never switches to it on its own.</p>
      </Modal>
    </div>
  );
}

/** Installed and downloadable models. Capabilities shown are what the server reported. */
export function ModelLibrary({
  models,
  providers,
  onDownload,
  onDelete,
}: {
  models: ModelVM[];
  providers: ProviderVM[];
  onDownload: (id: string) => void;
  onDelete: (id: string) => void;
}) {
  const [q, setQ] = useState("");
  const [tab, setTab] = useState<"installed" | "available">("installed");
  const [confirm, setConfirm] = useState<ModelVM | null>(null);
  const shown = models.filter((m) => m.installed === (tab === "installed") && m.name.toLocaleLowerCase().includes(q.trim().toLocaleLowerCase()));
  return (
    <div className="sky-root flex h-full min-h-0 flex-col">
      <div className="flex flex-wrap items-center gap-2 p-3">
        <div className="min-w-40 flex-1">
          <TextField label="Search models" hideLabel placeholder="Search models" leading={<IconSearch width={14} height={14} />} value={q} onChange={(e) => { setQ(e.target.value); }} />
        </div>
        <div role="group" aria-label="Show" className="flex rounded-md border border-control p-0.5">
          {(["installed", "available"] as const).map((t) => (
            <button
              key={t}
              type="button"
              aria-pressed={tab === t}
              onClick={() => {
                setTab(t);
              }}
              className={cx("rounded px-2.5 py-1 text-xs font-medium capitalize", tab === t ? "bg-ink text-ink-fg" : "text-muted hover:text-fg")}
            >
              {t}
            </button>
          ))}
        </div>
      </div>
      {shown.length === 0 ? (
        <EmptyState title={tab === "installed" ? "No models installed" : "Nothing to download"} icon={<IconDownload />}>
          {tab === "installed" ? "Download a model to chat without an internet connection." : "Models offered by your providers appear here."}
        </EmptyState>
      ) : (
        <ul aria-label={`${tab} models`} className="min-h-0 flex-1 divide-y divide-line overflow-y-auto border-t border-line">
          {shown.map((m) => (
            <li key={`${m.providerId}/${m.id}`} className="flex items-center gap-3 px-3 py-2.5">
              <div className="min-w-0 flex-1">
                <p className="truncate text-sm font-medium">{m.name}</p>
                <p className="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-2xs text-muted">
                  <span>{providers.find((p) => p.id === m.providerId)?.name}</span>
                  {m.size && <span>· {m.size}</span>}
                  {m.params && <span>· {m.params}</span>}
                  {m.context && <span>· {m.context} context</span>}
                  {m.vision && <Badge>Vision</Badge>}
                  {m.reasoning && <Badge>Reasoning</Badge>}
                  {m.tools && <Badge>Tools</Badge>}
                </p>
              </div>
              {m.installed ? (
                <Button
                  size="sm"
                  variant="ghost"
                  aria-label={`Delete ${m.name}`}
                  onClick={() => {
                    setConfirm(m);
                  }}
                >
                  <IconTrash width={14} height={14} /> Delete
                </Button>
              ) : (
                <Button
                  size="sm"
                  aria-label={`Download ${m.name}`}
                  onClick={() => {
                    onDownload(m.id);
                  }}
                >
                  <IconDownload width={14} height={14} /> Download
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      <Modal
        open={confirm !== null}
        title={`Delete ${confirm?.name ?? ""}?`}
        description="The model files are removed from this computer. You can download it again later."
        onClose={() => {
          setConfirm(null);
        }}
        width="sm"
        footer={
          <>
            <Button
              onClick={() => {
                setConfirm(null);
              }}
            >
              Cancel
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                if (confirm) onDelete(confirm.id);
                setConfirm(null);
              }}
            >
              Delete model
            </Button>
          </>
        }
      />
    </div>
  );
}

/** Active, queued and finished model downloads with pause/resume and cancel. */
export function DownloadManager({
  downloads,
  onPause,
  onResume,
  onCancel,
  onRetry,
  onClear,
}: {
  downloads: DownloadVM[];
  onPause: (id: string) => void;
  onResume: (id: string) => void;
  onCancel: (id: string) => void;
  onRetry: (id: string) => void;
  onClear: () => void;
}) {
  const finished = downloads.some((d) => d.state === "done");
  return (
    <div className="sky-root flex h-full min-h-0 flex-col">
      <header className="flex items-center justify-between gap-2 px-4 pt-3 pb-2">
        <h2 className="text-base font-semibold">Downloads</h2>
        <Button size="sm" variant="ghost" disabled={!finished} onClick={onClear}>
          Clear finished
        </Button>
      </header>
      {downloads.length === 0 ? (
        <EmptyState title="No downloads" icon={<IconDownload />}>Downloads you start from the model library show up here.</EmptyState>
      ) : (
        <ul className="min-h-0 flex-1 divide-y divide-line overflow-y-auto border-t border-line">
          {downloads.map((d) => (
            <li key={d.id} className="flex flex-col gap-1.5 px-4 py-3">
              <div className="flex items-center gap-2">
                <p className="min-w-0 flex-1 truncate text-sm font-medium">{d.model}</p>
                {d.state === "downloading" && (
                  <IconAction label={`Pause ${d.model}`} onClick={() => { onPause(d.id); }}>
                    <IconPause width={14} height={14} />
                  </IconAction>
                )}
                {d.state === "paused" && (
                  <IconAction label={`Resume ${d.model}`} onClick={() => { onResume(d.id); }}>
                    <IconPlay width={14} height={14} />
                  </IconAction>
                )}
                {d.state === "failed" && (
                  <Button size="sm" onClick={() => { onRetry(d.id); }}>
                    Retry
                  </Button>
                )}
                {d.state !== "done" && (
                  <IconAction label={`Cancel ${d.model}`} onClick={() => { onCancel(d.id); }}>
                    <IconClose width={14} height={14} />
                  </IconAction>
                )}
                {d.state === "done" && <IconCheck width={16} height={16} className="text-ok" aria-label="Finished" role="img" />}
              </div>
              {d.state !== "done" && d.state !== "failed" && <Progress label={`${d.model} download`} value={d.state === "queued" ? 0 : d.progress} tone={d.state === "paused" ? "warn" : "accent"} />}
              <p className={cx("flex items-center gap-1.5 text-2xs", d.state === "failed" ? "text-danger" : "text-muted")} role={d.state === "failed" ? "alert" : undefined}>
                {d.state === "downloading" && <Spinner size={10} />}
                {d.state === "downloading" && `${d.progress === null ? "Downloading" : `${Math.round(d.progress * 100)} %`} · ${d.speed ?? "…"} · ${d.eta ?? "estimating time"}`}
                {d.state === "paused" && `Paused at ${Math.round((d.progress ?? 0) * 100)} %`}
                {d.state === "queued" && "Waiting for the current download"}
                {d.state === "failed" && (d.error ?? "The download failed.")}
                {d.state === "done" && "Ready to use"}
              </p>
            </li>
          ))}
        </ul>
      )}
      <div className="px-4 pb-3">
        <PreviewNote>Sky can download and cancel today. Pause, resume and a queue are not implemented yet; this screen shows how they would look.</PreviewNote>
      </div>
    </div>
  );
}

function IconAction({ label, onClick, children }: { label: string; onClick: () => void; children: React.ReactNode }) {
  return (
    <button type="button" aria-label={label} title={label} onClick={onClick} className="grid size-7 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg">
      {children}
    </button>
  );
}
