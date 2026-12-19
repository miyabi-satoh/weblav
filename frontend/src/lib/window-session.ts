type WindowSessionUser = { windowSession: boolean } | null | undefined;

/** アプリのウィンドウで開いているか (→ docs/access.md「このコンピューターのユーザー」) */
export function isWindowSession(user: WindowSessionUser): boolean {
	return user?.windowSession === true;
}

/** このコンピューターのユーザーが、アプリのウィンドウで開いているか */
export function isOwnerWindow(user: { isOwner: boolean; windowSession: boolean }): boolean {
	return user.isOwner && user.windowSession;
}
