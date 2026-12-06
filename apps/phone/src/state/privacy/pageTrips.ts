import { Platform } from "react-native";
import { answerLeavesForPage } from "./exitClear";

let awayForPage = false;

export function noteAnswerForPage(request: { kind: string }, answer: { type: string }) {
  if (Platform.OS === "android" && answerLeavesForPage(request, answer)) awayForPage = true;
}

export const leftForPage = () => awayForPage;

export function backFromPage() {
  awayForPage = false;
}
