type WindowSessionUser = { windowSession: boolean } | null | undefined;

/** アプリのウィンドウで開いているか (→ docs/access.md「WebLAV を実行しているユーザー」) */
export function isWindowSession(user: WindowSessionUser): boolean {
	return user?.windowSession === true;
}

/** WebLAV を実行しているユーザーが、アプリのウィンドウで開いているか */
export function isOwnerWindow(user: { isOwner: boolean; windowSession: boolean }): boolean {
	return user.isOwner && user.windowSession;
}
