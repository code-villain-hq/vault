import { useEffect, useState } from "react";
import { read, write } from "../../lib/persist";

/**
 * Which groups of the Tickets board are closed, by epic key or `status:<name>`.
 * Remembered (TKT-14): closing an epic is a choice the board keeps, not one
 * to make again after every restart or trip to another tab.
 */
export function useShut() {
  const [shut, setShut] = useState<Record<string, boolean>>(() =>
    read<Record<string, boolean>>("ticketsShut", {}),
  );
  useEffect(() => {
    // Only the closed ones: an open group is the default and costs no key.
    write("ticketsShut", Object.fromEntries(Object.entries(shut).filter(([, closed]) => closed)));
  }, [shut]);
  return [shut, setShut] as const;
}
