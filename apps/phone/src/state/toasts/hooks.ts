import { useToasts } from "./store";

export const useToast = () => useToasts((s) => s.toast);

export const useDeckBarTop = () => useToasts((s) => s.barTopY);

export const usePageBarShown = () => useToasts((s) => s.pageBar);
export const usePageBarDark = () => useToasts((s) => s.pageBarDark);
