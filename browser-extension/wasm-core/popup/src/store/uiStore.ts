import { create } from "zustand";
import { viewFromUrl } from "../lib/walletPage";

export type PopupView =
  | "welcome"
  | "unlock"
  | "dashboard"
  | "send"
  | "receive"
  | "scan"
  | "companion"
  | "vote"
  | "crosslink"
  | "settings"
  | "activity"
  | "browser"
  | "rhea"
  | "bonsai";

type UiState = {
  view: PopupView;
  setView: (view: PopupView) => void;
  statusMessage: string | null;
  setStatusMessage: (message: string | null) => void;
  pendingFinalizer: string | null;
  setPendingFinalizer: (hex: string | null) => void;
  pendingBondPk: string | null;
  setPendingBondPk: (pk: string | null) => void;
};

export const useUiStore = create<UiState>((set) => ({
  view: viewFromUrl() ?? "welcome",
  setView: (view) => set({ view }),
  statusMessage: null,
  setStatusMessage: (message) => set({ statusMessage: message }),
  pendingFinalizer: null,
  setPendingFinalizer: (hex) => set({ pendingFinalizer: hex }),
  pendingBondPk: null,
  setPendingBondPk: (pk) => set({ pendingBondPk: pk })
}));

