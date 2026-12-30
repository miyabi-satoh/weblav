// 確かめ用のアプリの名前と置き場。作る側 (scripts/msix.mjs・scripts/bundle-mac.mjs) と確かめる側 (e2e/) が同じものを使う。
// scripts/ は VM に送られないので、ここに置く。どの OS の側からも読むので、ほかのモジュールを読み込まない

/** Windows の常用の版のパッケージの名前 (installer/msix/AppxManifest.xml の Identity の Name) */
export const DAILY_PACKAGE_NAME = 'amiiby.WebLAV';
/**
 * Windows の確かめ用の版のパッケージの名前。常用の版と別のパッケージにして、データ・ログイン時の起動・
 * ファイアウォールの規則を常用の版と分ける
 */
export const CHECK_PACKAGE_NAME = 'amiiby.WebLAV.E2E';
/** Windows の確かめ用の MSIX の、リポジトリからのパス。`revision` は版の4つ目 */
export const checkMsixFile = (revision) => `target/msix-e2e/weblav-e2e-${revision}.msix`;

/** macOS の確かめ用の束の名前。識別子も分けて、コンテナ・ログイン項目・LaunchServices の識別を常用の WebLAV と分ける */
export const CHECK_BUNDLE_NAME = 'WebLAV Check';
export const CHECK_BUNDLE_ID = 'com.amiiby.weblav.macos-check';
/** macOS の確かめ用の束の、リポジトリからのパス */
export const CHECK_BUNDLE = `target/release/bundle-check/${CHECK_BUNDLE_NAME}.app`;
