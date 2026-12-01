// A check is read-only. Requests are sequential and stop after a refusal;
// opening System Settings is a separate, explicit action at the end.
export async function checkMacPermissions({ invoke, locale, apple }) {
  const microphone = await invoke("microphone_permission_status", { requestAuthorization: false });
  const speech = apple ? (await invoke("apple_speech_status", { locale, requestAuthorization: false })).authorization : "notNeeded";
  const accessibility = (await invoke("get_vocabulary_learning_capability", {})).permissionGranted ? "authorized" : "denied";
  return { microphone, speech, accessibility };
}

export async function guideMacPermissions({ invoke, locale, apple, onUpdate = () => {} }) {
  let state = await checkMacPermissions({ invoke, locale, apple });
  onUpdate(state);
  if (state.microphone === "notDetermined") {
    state = { ...state, microphone: await invoke("microphone_permission_status", { requestAuthorization: true }) };
    onUpdate(state);
  }
  if (state.microphone !== "authorized") return state;
  if (apple && state.speech === "notDetermined") {
    state = { ...state, speech: (await invoke("apple_speech_status", { locale, requestAuthorization: true })).authorization };
    onUpdate(state);
  }
  if (apple && state.speech !== "authorized") return state;
  if (state.accessibility !== "authorized") await invoke("open_macos_privacy_settings", { permission: "accessibility" });
  return state;
}
