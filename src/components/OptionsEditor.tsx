import { useId, useState } from "react";
import { technicalInput } from "../useAction";

export interface OptionRow {
  id: number;
  key: string;
  value: string;
}

let nextId = 0;

export function optionRows(options?: Record<string, string>): OptionRow[] {
  return Object.entries(options ?? {}).map(([key, value]) => ({ id: nextId++, key, value }));
}

/** Suggestions only; any ssh_config keyword is accepted. */
const COMMON_OPTIONS = [
  "AddKeysToAgent",
  "Compression",
  "ConnectTimeout",
  "ForwardAgent",
  "IdentitiesOnly",
  "LocalForward",
  "ProxyCommand",
  "ProxyJump",
  "RemoteForward",
  "RequestTTY",
  "ServerAliveCountMax",
  "ServerAliveInterval",
  "SetEnv",
  "StrictHostKeyChecking",
  "UserKnownHostsFile",
];

interface Props {
  rows: OptionRow[];
  onChange: (rows: OptionRow[]) => void;
}

export function OptionsEditor({ rows, onChange }: Props) {
  const listId = useId();
  const labelId = useId();
  const [focusId, setFocusId] = useState<number | null>(null);

  const update = (id: number, patch: Partial<OptionRow>) =>
    onChange(rows.map((row) => (row.id === id ? { ...row, ...patch } : row)));

  const add = () => {
    const row = { id: nextId++, key: "", value: "" };
    setFocusId(row.id);
    onChange([...rows, row]);
  };

  return (
    <div className="options" role="group" aria-labelledby={labelId}>
      <div>
        <span id={labelId} className="field__label">
          Other options
        </span>
        <p className="field__hint">Any other ssh_config settings for this host, such as ProxyJump or ForwardAgent.</p>
      </div>

      {rows.map((row) => (
        <div className="options__row" key={row.id}>
          <input
            {...technicalInput}
            className="input input--mono"
            list={listId}
            placeholder="Option"
            aria-label="Option name"
            value={row.key}
            autoFocus={row.id === focusId}
            onChange={(e) => update(row.id, { key: e.target.value })}
          />
          <input
            {...technicalInput}
            className="input input--mono"
            placeholder="Value"
            aria-label={`Value for ${row.key || "option"}`}
            value={row.value}
            onChange={(e) => update(row.id, { value: e.target.value })}
          />
          <button
            type="button"
            className="icon-btn"
            aria-label={`Remove ${row.key || "option"}`}
            onClick={() => onChange(rows.filter((r) => r.id !== row.id))}
          >
            ×
          </button>
        </div>
      ))}

      <div>
        <button type="button" className="btn btn--small" onClick={add}>
          + Add option
        </button>
      </div>

      <datalist id={listId}>
        {COMMON_OPTIONS.map((option) => (
          <option key={option} value={option} />
        ))}
      </datalist>
    </div>
  );
}
