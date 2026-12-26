type Playing = { key: string | number; title: string; url: string; isOwn: boolean };
export const player = $state<{ current?: Playing; message: string }>({ message: "" });
