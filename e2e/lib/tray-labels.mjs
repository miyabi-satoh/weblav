// トレイのメニューの文言。src/tray/mod.rs の TrayLocale の文言と同じものを並べる (変えたら両方を直す)
export const TRAY_LABELS = {
	ja: {
		appOpen: 'WebLAV を開く',
		manual: 'マニュアル',
		loginItem: 'ログイン時に起動',
		loginItemNeedsApproval: 'ログイン時に起動 (システム設定で許可してください)',
		signInItem: 'サインイン時に起動',
		signInItemLocked: 'サインイン時に起動 (Windows の設定で止められています)',
		restart: '再起動',
		quit: '終了',
		language: '表示言語 (Language)',
		systemLanguage: 'システム',
		portMoved: (configured, actual) => `ポート ${configured} を使えないため、${actual} で実行中です`
	},
	en: {
		appOpen: 'Open WebLAV',
		manual: 'Manual',
		loginItem: 'Start at Login',
		loginItemNeedsApproval: 'Start at Login (allow it in System Settings)',
		signInItem: 'Start at Sign-In',
		signInItemLocked: 'Start at Sign-In (turned off in Windows Settings)',
		restart: 'Restart',
		quit: 'Quit',
		language: 'Language',
		systemLanguage: 'System',
		portMoved: (configured, actual) =>
			`Port ${configured} is unavailable, so WebLAV is running on ${actual}`
	}
};

/** メニューの項目の並び (区切りは空)。`loginItem` は、ログイン時の起動の項目の文言 (Windows は `signInItem`) */
export const menuTitles = (labels, loginItem = labels.loginItem) => [
	labels.appOpen,
	labels.manual,
	'',
	labels.language,
	loginItem,
	'',
	labels.restart,
	labels.quit
];

/** 言語の選択肢の名前 (src/tray/mod.rs の JAPANESE_LABEL・ENGLISH_LABEL と同じ)。メニューの言語によらない */
export const LANGUAGE_NAMES = { ja: '日本語', en: 'English' };

/** 言語を選ぶ前の、「表示言語」のサブメニューの項目 */
export const initialLanguageItems = (labels) => [
	{ title: labels.systemLanguage, checked: true },
	{ title: LANGUAGE_NAMES.ja, checked: false },
	{ title: LANGUAGE_NAMES.en, checked: false }
];

/** OS の優先する言語 (`ja-JP` など) から、トレイの表示言語を決める (src/tray/mod.rs の locale_from_name と同じ) */
export function labelsFor(languageTag) {
	return languageTag.split(/[-_.@]/)[0].toLowerCase() === 'ja' ? TRAY_LABELS.ja : TRAY_LABELS.en;
}

/** Windows の表示言語の LANGID (`GetUserDefaultUILanguage`) から決める (src/tray/mod.rs の locale_from_langid と同じ) */
export function labelsForLangId(langId) {
	// LANG_JAPANESE。下位10ビットが主の言語
	return (langId & 0x3ff) === 0x11 ? TRAY_LABELS.ja : TRAY_LABELS.en;
}
