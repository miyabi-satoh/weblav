/** パスワードとその確認の欄が食い違っているか。確認の欄が空の間は、まだ入れていないだけなので食い違いにしない。 */
export function passwordMismatch(password: string, confirm: string): boolean {
	return confirm !== '' && password !== confirm;
}
