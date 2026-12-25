/** The breadcrumbs of a page whose name is only known once it is read. */
export interface Crumb {
  text: string;
  href?: string;
}

export const trail = $state({ items: [] as Crumb[] });
