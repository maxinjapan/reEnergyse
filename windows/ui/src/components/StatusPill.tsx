import { useEffect, useRef, useState } from "react";
import type { DeviceState, DeviceTransport } from "../types";
import { formatError } from "../formatError";
import { ipc } from "../ipc";
import { Icon } from "./Icon";

type Phase = "idle" | "syncing" | "failed";

interface Props {
  state: DeviceState | null;
  /** External signal — toolbar tells us when a sync is running. */
  phase?: Phase;
  onConnect?: () => void;
  onDisconnect?: () => Promise<void> | void;
  /** Refetch device state after a popover action changed it
   *  (settings saved, password / host key forgotten). */
  onChanged?: () => Promise<void> | void;
}

/* Compact device status. Click opens a small popover with details and
 * a Disconnect button. The pill animates between states with a tinted
 * dot — green when connected, amber when reachable, blue+pulse during
 * sync, red on failure, grey when offline. */
export function StatusPill({
  state,
  phase = "idle",
  onConnect,
  onDisconnect,
  onChanged,
}: Props) {
  const [open, setOpen] = useState(false);
  const hostRef = useRef<HTMLSpanElement | null>(null);

  // Click-outside / escape close.
  useEffect(() => {
    if (!open) return;
    function onDown(e: MouseEvent) {
      if (!hostRef.current) return;
      if (!hostRef.current.contains(e.target as Node)) setOpen(false);
    }
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") setOpen(false);
    }
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const label = pickLabel(state, phase);

  return (
    <span ref={hostRef} className="popover-host">
      {/*
        Real `<button>` rather than a `role="button"` span so screen
        readers, focus rings, and Enter/Space handling all come for
        free. The visual is identical because `.pill.clickable`
        already styles a clickable pill.
      */}
      <button
        type="button"
        className={`pill ${label.toneClass} clickable pill-button`}
        onClick={() => state && setOpen((v) => !v)}
        aria-haspopup="dialog"
        aria-expanded={open ? "true" : "false"}
        title={label.title}
        disabled={!state}
      >
        <span className={`pill-dot${label.live ? " live" : ""}`} />
        {label.text}
      </button>
      {open && state && (
        <DevicePopover
          state={state}
          phase={phase}
          onConnect={() => {
            setOpen(false);
            onConnect?.();
          }}
          onDisconnect={async () => {
            setOpen(false);
            await onDisconnect?.();
          }}
          onForgetPassword={async () => {
            await ipc.forgetDevicePassword();
            setOpen(false);
            await onChanged?.();
          }}
          onForgetHostKey={async () => {
            await ipc.forgetDeviceHostKey();
            setOpen(false);
            await onChanged?.();
          }}
          onSettingsSaved={async () => {
            await onChanged?.();
          }}
        />
      )}
    </span>
  );
}

function DevicePopover({
  state,
  phase,
  onConnect,
  onDisconnect,
  onForgetPassword,
  onForgetHostKey,
  onSettingsSaved,
}: {
  state: DeviceState;
  phase: Phase;
  onConnect: () => void;
  onDisconnect: () => Promise<void>;
  onForgetPassword: () => Promise<void>;
  onForgetHostKey: () => Promise<void>;
  onSettingsSaved: () => Promise<void>;
}) {
  const [busy, setBusy] = useState(false);
  return (
    // `popover-start` anchors the popover to the left edge of the
    // pill. The default `.popover` rule flares leftward (right for
    // the kebab on the toolbar's right edge), but this pill sits
    // on the LEFT of the toolbar so the default would overflow
    // the window — see the matching CSS comment.
    <div className="popover popover-start" onClick={(e) => e.stopPropagation()}>
      <div style={{ marginBottom: "var(--space-3)" }}>
        <div style={{ fontWeight: 600, marginBottom: 2 }}>
          {state.info?.model ?? "reMarkable"}
        </div>
        <div className="muted small">{statusSentence(state, phase)}</div>
      </div>
      <dl className="kv">
        {state.info?.serial && (
          <>
            <dt>Serial</dt>
            <dd className="mono small">{state.info.serial}</dd>
          </>
        )}
        {state.info?.software_version && (
          <>
            <dt>Software</dt>
            <dd className="small">{state.info.software_version}</dd>
          </>
        )}
        <dt>Endpoint</dt>
        <dd className="mono small">{state.endpoint}</dd>
        <dt>Password</dt>
        <dd className="small">
          {state.has_stored_password ? "Saved in keychain" : "Not saved"}
        </dd>
      </dl>
      <div
        className="menu-divider"
        style={{ margin: "var(--space-3) 0", height: 1, background: "var(--border)" }}
      />
      <div style={{ display: "flex", gap: "var(--space-2)", flexWrap: "wrap" }}>
        {state.connected ? (
          <button
            onClick={async () => {
              setBusy(true);
              try {
                await onDisconnect();
              } finally {
                setBusy(false);
              }
            }}
            disabled={busy}
          >
            <Icon name="unplug" /> Disconnect
          </button>
        ) : (
          <button
            className="primary"
            onClick={onConnect}
            disabled={!state.reachable}
          >
            <Icon name="plug" /> Connect
          </button>
        )}
        {state.has_stored_password && (
          <button onClick={onForgetPassword}>
            Forget password
          </button>
        )}
        {state.has_recorded_host_key && (
          // Surfaces after a `HostKeyChanged` error so the user has a
          // visible recovery path without editing `known_hosts.json`
          // by hand. The button is destructive in spirit — clearing
          // the pin opens a TOFU window on the next connect — but the
          // popover already requires the user to click into it, so a
          // typed `title=` warning is enough; no extra confirm modal.
          <button
            onClick={onForgetHostKey}
            title="Clear the pinned SSH fingerprints (USB and Wi-Fi) for this tablet. The next connect will record the live key under TOFU. Only do this if you trust the tablet (e.g. factory reset) — otherwise an impostor could pin themselves."
          >
            Forget host key
          </button>
        )}
      </div>
      <div
        className="menu-divider"
        style={{ margin: "var(--space-3) 0", height: 1, background: "var(--border)" }}
      />
      <DeviceSettingsForm state={state} onSaved={onSettingsSaved} />
    </div>
  );
}

/* Wi-Fi address + auto-connect. USB (10.11.99.1) is always tried
 * first; the Wi-Fi address is the fallback when the tablet isn't
 * plugged in. */
function DeviceSettingsForm({
  state,
  onSaved,
}: {
  state: DeviceState;
  onSaved: () => Promise<void>;
}) {
  const [wifiHost, setWifiHost] = useState(state.wifi_host ?? "");
  const [autoConnect, setAutoConnect] = useState(state.auto_connect);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const dirty =
    wifiHost.trim() !== (state.wifi_host ?? "") || autoConnect !== state.auto_connect;

  async function save() {
    setBusy(true);
    setError(null);
    try {
      await ipc.setDeviceSettings(wifiHost.trim() || null, autoConnect);
      setSaved(true);
      await onSaved();
    } catch (e) {
      setError(formatError(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        if (dirty && !busy) void save();
      }}
    >
      <label className="small" htmlFor="device-wifi-host" style={{ display: "block", marginBottom: 4 }}>
        Wi-Fi address
      </label>
      <input
        id="device-wifi-host"
        type="text"
        className="mono"
        placeholder="e.g. 192.168.1.40"
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        value={wifiHost}
        onChange={(e) => {
          setWifiHost(e.target.value);
          setSaved(false);
        }}
      />
      <div className="muted small" style={{ margin: "4px 0 var(--space-2)" }}>
        Used when USB isn't connected. Needs SSH over Wi-Fi enabled on the tablet.
      </div>
      <label style={{ display: "flex", alignItems: "center", gap: 8, margin: "0 0 var(--space-2)" }}>
        <input
          type="checkbox"
          checked={autoConnect}
          onChange={(e) => {
            setAutoConnect(e.target.checked);
            setSaved(false);
          }}
        />
        <span className="small">Connect automatically when the tablet appears</span>
      </label>
      {error && (
        <div className="small" role="alert" style={{ color: "var(--err)", marginBottom: "var(--space-2)" }}>
          {error}
        </div>
      )}
      <div style={{ display: "flex", alignItems: "center", gap: "var(--space-2)" }}>
        <button type="submit" disabled={!dirty || busy}>
          Save
        </button>
        {saved && !dirty && <span className="muted small">Saved</span>}
      </div>
    </form>
  );
}

function viaLabel(via: DeviceTransport | null): string {
  return via === "wifi" ? "Wi-Fi" : "USB";
}

function pickLabel(
  state: DeviceState | null,
  phase: Phase,
): { text: string; title: string; toneClass: string; live: boolean } {
  if (!state) {
    return { text: "Loading…", title: "Loading device state", toneClass: "", live: false };
  }
  if (phase === "syncing") {
    return {
      text: "Syncing…",
      title: "Sync in progress",
      toneClass: "pill-accent",
      live: true,
    };
  }
  if (phase === "failed") {
    return {
      text: "Sync failed",
      title: "Last sync failed",
      toneClass: "pill-err",
      live: false,
    };
  }
  if (state.connected && state.info) {
    return {
      text: `Connected · ${state.info.model}${state.connected_via === "wifi" ? " · Wi-Fi" : ""}`,
      title: state.info.serial ? `Serial ${state.info.serial}` : "Connected",
      toneClass: "pill-ok",
      live: false,
    };
  }
  if (state.reachable) {
    return {
      text: "Tablet detected",
      title: `Tablet found over ${viaLabel(state.reachable_via)} but not connected`,
      toneClass: "pill-warn",
      live: false,
    };
  }
  return {
    text: "No tablet",
    title: state.wifi_host ? "No tablet on USB or Wi-Fi" : "No tablet plugged in",
    toneClass: "",
    live: false,
  };
}

function statusSentence(state: DeviceState, phase: Phase): string {
  if (phase === "syncing") return "Syncing now";
  if (phase === "failed") return "The last sync did not finish";
  if (state.connected) return `Connected over ${viaLabel(state.connected_via)}`;
  if (state.reachable) return `Found over ${viaLabel(state.reachable_via)} — not connected`;
  return state.wifi_host
    ? "Plug in your tablet over USB, or wake it on Wi-Fi"
    : "Plug in your tablet over USB";
}
