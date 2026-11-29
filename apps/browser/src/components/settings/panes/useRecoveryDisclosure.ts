import { useCallback, useEffect, useRef } from "react";
import { recoveryDisclosure, type RecoveryDisclosure } from "../../../state/sync/recoveryKit";

export function useRecoveryDisclosure(onRevoked: () => void) {
  const revoked = useRef(onRevoked);
  revoked.current = onRevoked;
  const current = useRef<RecoveryDisclosure | null>(null);
  useEffect(() => {
    const opened = recoveryDisclosure(() => revoked.current());
    current.current = opened;
    return () => {
      if (current.current === opened) current.current = null;
      opened.close();
    };
  }, []);
  return useCallback(<T,>(start: () => Promise<T> | T | undefined): Promise<T | null> => {
    const disclosure = current.current;
    return disclosure?.open ? disclosure.guard(start()) : Promise.resolve(null);
  }, []);
}
