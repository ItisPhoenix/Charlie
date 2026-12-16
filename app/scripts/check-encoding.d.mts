export interface EncodingIssue {
  name: string;
  line: number;
  kind: string;
  detail: string;
}

export interface EncodingScan {
  ok: boolean;
  files: number;
  issues: EncodingIssue[];
}

export declare function scanText(name: string, text: string): Omit<EncodingScan, "files">;
export declare function scanWorkspace(root?: string, includeDist?: boolean): EncodingScan;
