import * as L from "../model/model";
import { tableCells, table } from "../ui/core";
import { card, ev, status } from "./pieces";
import { askConfirm, projectName, state } from "./store";
import { manageChange } from "./settings-actions";
import { catalogStale, manageNote } from "./settings-fields";
import * as server from "../query/server";

export function credentialAction(
  row: { id?: string },
  word: string,
  path: string,
  body: string,
  done: string,
  danger?: boolean,
) {
  return (
    <button
      key={word.toLowerCase() + ":" + row.id}
      type="button"
      className={danger ? "danger" : ""}
      data-key={word.toLowerCase() + ":" + row.id}
      disabled={state.acting}
      onClick={() =>
        askConfirm(word + " " + row.id, body, word, () => manageChange(path, { id: row.id }, done))
      }
    >
      {word}
    </button>
  );
}

export function credentialsCard() {
  const rows = server.credentials();
  const columns = [
    ["Credential", "name"],
    ["Project", "wrap"],
    ["Purpose", ""],
    ["State", ""],
    ["Public key", "mono optional"],
    ["", "actions right"],
  ];
  return [
    manageNote(),
    card(
      "Credentials",
      [
        <span className="count">{String(rows.length)}</span>,
        <span className="grow" />,
        catalogStale(),
      ],
      <p className="card-note">
        Secrets are sealed on the server and are never sent to this page. Only ids, purposes and
        public keys are listed.
      </p>,
      !state.manage.credentialsKnown && rows.length === 0 ? (
        <p className="empty">
          {ev("catalog") === "loading"
            ? "Reading credentials\u2026"
            : "Credentials could not be read. This is not an empty list."}
        </p>
      ) : rows.length === 0 ? (
        <p className="empty">No credential is stored.</p>
      ) : (
        table(
          columns,
          rows.map((row) => (
            <tr key={"credential:" + row.id} data-key={"credential:" + row.id}>
              {tableCells(columns, [
                <span className="mono">{row.id}</span>,
                projectName(row.projectId) || "\u2014",
                (row.purpose || "").replace(/_/g, " ") || "\u2014",
                status(row.usable ? "ok" : "warn", row.usable ? "Usable" : "Not usable"),
                row.publicKey ? (
                  <span title={row.publicKey}>{L.shortKey(row.publicKey)}</span>
                ) : (
                  "\u2014"
                ),
                [
                  credentialAction(
                    row,
                    "Rotate",
                    "/v1/operator/credentials/rotate",
                    "The previous secret stops working.",
                    "Credential rotated.",
                  ),
                  credentialAction(
                    row,
                    "Revoke",
                    "/v1/operator/credentials/revoke",
                    "It can no longer be used.",
                    "Credential revoked.",
                  ),
                  credentialAction(
                    row,
                    "Delete",
                    "/v1/operator/credentials/delete",
                    "The sealed secret is removed.",
                    "Credential deleted.",
                    true,
                  ),
                ],
              ])}
            </tr>
          )),
        )
      ),
      <div className="card-foot">
        <span className="grow">
          A backup holds the sealed credentials. It does not include plaintext.
        </span>
        <button
          key={"credential-backup"}
          type="button"
          data-key="credential-backup"
          disabled={state.acting}
          onClick={() =>
            manageChange(
              "/v1/operator/credentials/backup",
              {},
              "Backup downloaded. It does not include plaintext.",
              (data) => {
                const link = document.createElement("a");
                const address = globalThis.URL.createObjectURL(
                  new globalThis.Blob([JSON.stringify(data)], { type: "application/json" }),
                );
                link.href = address;
                link.download = "watchdog-credentials-backup.json";
                link.click();
                setTimeout(() => globalThis.URL.revokeObjectURL(address), 1000);
              },
            )
          }
        >
          Download credential backup
        </button>
      </div>,
    ),
  ];
}
