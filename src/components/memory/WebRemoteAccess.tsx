// SPDX-License-Identifier: AGPL-3.0-only
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { getRemoteAccessStatus, toggleRemoteAccess } from "../../lib/tauri";
import { Button, Card, SectionHeader, StatusChip } from "./settings/primitives";
import { RemoteErrorMessage, secondaryText } from "./remoteAccessParts";

/**
 * Web access in the browser build: what it is doing now, and a way to stop it.
 * Pairing an app and choosing what it sees stay in the app on this computer.
 */
export function WebRemoteAccess() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const status = useQuery({ queryKey: ["webRemoteAccess"], queryFn: getRemoteAccessStatus });
  const stop = useMutation({
    mutationFn: () => toggleRemoteAccess(false),
    onSettled: () => queryClient.invalidateQueries({ queryKey: ["webRemoteAccess"] }),
  });
  const current = status.data;
  const running = current?.status === "connected" || current?.status === "starting";
  return (
    <div className="min-w-0 space-y-4">
      <SectionHeader label={t("remoteAccess.title")} />
      <Card padding="card">
        <div className="min-w-0 space-y-3">
          <p className={secondaryText}>{t("remoteAccess.webNeedsApp")}</p>
          {current?.status === "connected" && <StatusChip state={{ kind: "up" }} label={t("remoteAccess.statusConnected")} />}
          {current?.status === "starting" && <StatusChip state={{ kind: "probing" }} label={t("remoteAccess.statusConnecting")} />}
          {current?.status === "off" && <StatusChip state={{ kind: "idle" }} label={t("remoteAccess.statusOff")} />}
          {current?.status === "error" && <RemoteErrorMessage error={current.error} />}
          {stop.isError && <RemoteErrorMessage error={stop.error} />}
          {(running || current?.status === "error") && (
            <Button variant="secondary" size="sm" loading={stop.isPending} onClick={() => stop.mutate()}>
              {t("remoteAccess.stopAccess")}
            </Button>
          )}
        </div>
      </Card>
    </div>
  );
}
