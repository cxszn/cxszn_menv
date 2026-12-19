export function phpSitePathKey(path: string) {
  return path.trim().replaceAll('/', '\\').replace(/^\\\\\?\\/, '')
    .split(/\\+/).filter((part) => part !== '.').join('\\').replace(/\\$/, '').toLowerCase();
}

export function phpSiteName(docroot: string) {
  const parts = docroot.trim().split(/[\\/]+/).filter(Boolean);
  const leaf = parts.at(-1) ?? '';
  const parent = parts.at(-2);
  const name = /^(public|web)$/i.test(leaf) && parent && !parent.endsWith(':') ? parent : leaf;
  return Array.from(name.replace(/\p{Cc}/gu, '').trim()).slice(0, 80).join('') || '本地网站';
}
