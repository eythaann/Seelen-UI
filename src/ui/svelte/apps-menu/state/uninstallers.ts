/** File names used by the uninstallers themselves: uninstall.exe, uninstaller.exe, uninst.exe, unins000.exe */
const UNINSTALLER_EXECUTABLE = /^(uninstall(er)?|uninst|unins\d+)\.exe$/i;

function getFilename(path: string): string {
  return path.slice(Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/")) + 1);
}

/**
 * Whether a start menu entry is the uninstaller of another app ("Uninstall Foo.lnk").
 *
 * Apps that only have the word in their name ("Bulk Crap Uninstaller.lnk") are not uninstallers.
 */
export function isUninstallerShortcut(path: string, target?: string | null): boolean {
  const filename = getFilename(path);
  return /^uninstall\b/i.test(filename) ||
    UNINSTALLER_EXECUTABLE.test(filename) ||
    (!!target && UNINSTALLER_EXECUTABLE.test(getFilename(target)));
}
