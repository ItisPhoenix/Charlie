/** Phase 5.4 authority audit events. No token, key or secret is ever persisted. */

export type AuthorityAuditEventName =
  | "activation_attempt"
  | "activation_success"
  | "grant_created"
  | "attestation_verification"
  | "attestation_rejection"
  | "revocation"
  | "owner_verification_failed";

export interface AuthorityAuditEvent {
  event: AuthorityAuditEventName;
  eventId: string;
  timestamp?: string;
  actor?: string;
  deviceId?: string;
  spaceId?: string;
  authorityId?: string;
  activationTxn?: string;
  scopes?: readonly string[];
  outcome?: "allowed" | "denied";
  reason?: string;
  correlationId?: string;
}

export interface AuthorityAuditSink {
  append(event: AuthorityAuditEvent): Promise<void> | void;
}

const SENSITIVE_FIELD = /token|secret|password|private|signature|authorization|key|credential|bearer|proof|challenge|nonce|correlation/i;

export function redactAuditEvent(event: AuthorityAuditEvent): Record<string, unknown> {
  const result: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(event)) {
    if (SENSITIVE_FIELD.test(key)) continue;
    result[key] = value;
  }
  return result;
}

/** In-memory auditable sink with event-id dedupe. Production sinks can wrap the audit DB. */
export class InMemoryAuthorityAudit implements AuthorityAuditSink {
  readonly events: Array<Record<string, unknown>> = [];

  append(event: AuthorityAuditEvent): void {
    if (!/^[A-Za-z0-9_-]{1,128}$/.test(event.eventId)) throw new Error("invalid audit event id");
    if (this.events.some((row) => row.eventId === event.eventId)) return;
    this.events.push(redactAuditEvent(event));
  }
}

export class SetNonceGuard {
  private readonly seen = new Map<string, number>();

  constructor(
    private readonly ttlMs = 600_000,
    private readonly maxEntries = 4096,
  ) {}

  consume(nonce: string, now: number = Date.now()): boolean {
    if (!/^[A-Za-z0-9_-]{16,128}$/.test(nonce)) return false;
    for (const [key, expires] of this.seen) if (expires <= now) this.seen.delete(key);
    if (this.seen.has(nonce)) return false;
    this.seen.set(nonce, now + this.ttlMs);
    if (this.seen.size > this.maxEntries) {
      const oldest = [...this.seen.entries()].sort((a, b) => a[1] - b[1]).slice(0, this.seen.size - this.maxEntries);
      for (const [key] of oldest) this.seen.delete(key);
    }
    return true;
  }
}
