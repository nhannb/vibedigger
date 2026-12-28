import type { Page } from "./api.ts";

export interface LibraryResults<T> {
  page?: Page<T>;
  error?: string;
  preview?: number;
  more?: string;
  view?: string;
  label: string;
}
