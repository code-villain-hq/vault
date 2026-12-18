import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { api } from "../../lib/api";
import { creditsText, limitsTitle, limitWindows, providerName } from "../../lib/limits";
import type { PlanLimits } from "../../lib/types-limits";
import { useNow, useStore } from "../../store";

/**
 * How much of each agent plan is used and when each window starts over,
 * always in the sidebar's corner (§27). Click a row to ask for a new reading.
 * Claude can be checked before its first reading; failed lookups leave the
 * numbers and their read time intact.
 */
export function PlanLimitsStrip() {
  const fail = useStore((s) => s.fail);
  // Minutes are the finest a countdown shows.
  const now = useNow(30_000);
  const [limits, setLimits] = useState<PlanLimits[]>([]);
  const [asking, setAsking] = useState<string | null>(null);
  const [claudeError, setClaudeError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    api
      .planLimits()
      .then((l) => {
        if (current) setLimits(l);
      })
      .catch(fail);
    const p = listen<PlanLimits[]>("limits:changed", (e) => setLimits(e.payload));
    return () => {
      current = false;
      void p.then((un) => un());
    };
  }, [fail]);

  const refresh = async (provider: string) => {
    setAsking(provider);
    try {
      if (provider === "claude") {
        setClaudeError(null);
        const claude = await api.refreshClaudeLimits();
        setLimits((previous) => [claude, ...previous.filter((l) => l.provider !== "claude")]);
      } else {
        setLimits(await api.refreshPlanLimits());
      }
    } catch (error) {
      if (provider === "claude") {
        setClaudeError(error instanceof Error ? error.message : String(error));
      } else {
        fail(error);
      }
    } finally {
      setAsking(null);
    }
  };

  const rows = limits.some((l) => l.provider === "claude") ? limits : [null, ...limits];
  return (
    <div className="plan-limits" aria-label="Agent plan limits">
      {rows.map((reading) => {
        const provider = reading?.provider ?? "claude";
        const credits = creditsText(reading?.credits);
        const name = providerName(provider);
        return (
          <div key={provider}>
            <button
              type="button"
              className="plan-limit"
              title={reading ? limitsTitle(reading, now) : "Click to check Claude usage."}
              aria-busy={asking === provider}
              disabled={asking !== null}
              onClick={() => void refresh(provider)}
            >
              <span className="plan-name">{name}</span>
              {asking === provider && !reading && <span>Checking…</span>}
              {asking !== provider && !reading && <span>Check usage</span>}
              {reading &&
                limitWindows(reading, now).map((w) => (
                  <span key={w.label} className={`plan-window ${w.tone}`}>
                    <span className="plan-label">{w.label}</span> {w.used}
                    {w.left && <span className="plan-left"> {w.left}</span>}
                  </span>
                ))}
              {credits && <span className="plan-credits plan-window">Credits: {credits}</span>}
            </button>
            {provider === "claude" && claudeError && (
              <div className="plan-error" role="alert">
                {claudeError}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
