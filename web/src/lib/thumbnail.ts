/**
 * The address a page loads a small picture from. The stored address stays as it
 * is, because the larger picture goes into the files' tags.
 */
export function thumbnail(url: string): string {
  // The server keeps a copy of pictures from this slow host.
  if (url.startsWith("https://coverartarchive.org/")) {
    return `/api/cover?url=${encodeURIComponent(url)}`;
  }
  // Deezer makes any size that the address names.
  return url.replace(/(\.dzcdn\.net\/images\/.+\/)(?:[5-9]\d{2}|\d{4,})x\d+-/, "$1250x250-");
}
