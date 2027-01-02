/** What a page with unsaved changes tells the app, which asks it before it is left. */
export const unsaved = $state<{ ask?: (leave: () => void) => void }>({});
