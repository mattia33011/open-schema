/** macOS, as its web view names itself (there the window keeps the system buttons). */
export const isMac = (userAgent: string) => userAgent.includes('Macintosh');
