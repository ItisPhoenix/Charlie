/** Device-originated revocation reports are ignored until a consumer opts in. */

export interface AuthorityRevocationReport {
  /** The signed base64url directive envelope from the authenticated device. */
  envelope: string;
  deviceId: string;
  userId: string;
}

export type AuthorityRevocationReportHook = (
  report: AuthorityRevocationReport,
) => void | Promise<void>;

/** Safe default: records nothing and never throws into the device socket. */
export const ignoreAuthorityRevocationReport: AuthorityRevocationReportHook = () => undefined;
