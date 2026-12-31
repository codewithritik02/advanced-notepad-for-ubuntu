import { useCallback, useEffect, useRef, useState } from "react";
import { backupStorage } from "../../services/storage/backup";
import { logger } from "../../utils/logger";
import { pickActionableBackupWarning } from "../../features/backup/utils/backupAlertUtils";

export interface BackupAlertState {
  type: "warning" | "error" | "critical" | "info";
  message: string;
  code?: string;
  title?: string;
}

interface UseBackupAlertsOptions {
  isStorageReady: boolean;
  isAppLocked: boolean;
}

/**
 * Manages automatic backup checks, health warning evaluation, and dismissible alert state.
 */
export function useBackupAlerts({ isStorageReady, isAppLocked }: UseBackupAlertsOptions) {
  const [backupAlert, setBackupAlert] = useState<BackupAlertState | null>(null);
  const [dismissedBackupCodes, setDismissedBackupCodes] = useState<Set<string>>(new Set());
  const dismissedBackupCodesRef = useRef<Set<string>>(dismissedBackupCodes);

  useEffect(() => {
    dismissedBackupCodesRef.current = dismissedBackupCodes;
  }, [dismissedBackupCodes]);

  useEffect(() => {
    if (!backupAlert) return;
    const timer = setTimeout(() => {
      if (backupAlert.code) {
        setDismissedBackupCodes((prev) => new Set(prev).add(backupAlert.code!));
      }
      setBackupAlert(null);
    }, 6000);
    return () => clearTimeout(timer);
  }, [backupAlert]);

  useEffect(() => {
    if (!isStorageReady || isAppLocked) return;

    const evaluateBackupHealthAndRun = async (isStartup: boolean) => {
      try {
        await backupStorage.checkAndRunAutomaticBackup(isStartup);
      } catch (err: unknown) {
        const errorMsg =
          err instanceof Error
            ? err.message
            : typeof err === "string"
            ? err
            : "Automatic backup failed.";
        logger.warn("Automatic backup check failed:", { error: errorMsg });
        setBackupAlert({
          type: "error",
          title: "Automatic Backup Failed",
          message: errorMsg,
          code: "AUTOMATIC_BACKUP_EXECUTION_FAILED",
        });
      }

      try {
        const health = await backupStorage.getHealthStatus();
        const actionableWarn = pickActionableBackupWarning(
          health.warnings,
          dismissedBackupCodesRef.current
        );
        if (actionableWarn) {
          setBackupAlert({
            type: actionableWarn.level === "critical" ? "error" : "warning",
            title: "Backup Warning",
            message: `${actionableWarn.message} ${actionableWarn.detail || ""}`.trim(),
            code: actionableWarn.code,
          });
        }
      } catch (healthErr) {
        logger.warn("Failed to check backup health status:", { error: String(healthErr) });
      }
    };

    evaluateBackupHealthAndRun(true);
    const intervalId = window.setInterval(() => {
      evaluateBackupHealthAndRun(false);
    }, 60_000);

    return () => {
      window.clearInterval(intervalId);
    };
  }, [isStorageReady, isAppLocked]);

  const dismissBackupAlert = useCallback(() => {
    if (backupAlert?.code) {
      setDismissedBackupCodes((prev) => new Set(prev).add(backupAlert.code!));
    }
    setBackupAlert(null);
  }, [backupAlert]);

  return {
    backupAlert,
    setBackupAlert,
    dismissedBackupCodes,
    dismissBackupAlert,
  };
}
