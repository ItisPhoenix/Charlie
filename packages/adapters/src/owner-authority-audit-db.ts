/** Persistent audit adapter for Phase 5.4 authority events. */
import type { AuthorityAuditEvent, AuthorityAuditSink } from "./owner-authority-audit.js";
import { redactAuditEvent } from "./owner-authority-audit.js";

export interface AuditEventWriter {
  create(args: { data: Record<string, unknown> }): Promise<unknown>;
}

export interface AuditEventReader {
  findUnique(args: { where: { id: string } }): Promise<unknown>;
}

/** Maps authority events onto the existing audit_events table via Prisma. */
export class DatabaseAuthorityAudit implements AuthorityAuditSink {
  constructor(
    private readonly prisma: { auditEvent: AuditEventWriter & AuditEventReader },
    private readonly organizationId: string,
  ) {}

  async append(event: AuthorityAuditEvent): Promise<void> {
    const redacted = redactAuditEvent(event);
    const outcome = event.outcome === "allowed" ? "success" : "denied";
    // eventId is the primary key: duplicate events fail the insert and are ignored.
    try {
      await this.prisma.auditEvent.create({
        data: {
          id: event.eventId,
          organizationId: this.organizationId,
          spaceId: event.spaceId ?? null,
          spaceName: null,
          actorType: "user",
          actorId: event.actor ?? null,
          actorLabel: null,
          action: `owner_authority.${event.event}`,
          targetType: "owner_authority",
          targetId: event.authorityId ?? null,
          targetLabel: null,
          outcome,
          runId: null,
          threadId: null,
          ip: null,
          userAgent: null,
          metadata: {
            eventId: event.eventId,
            activationTxn: event.activationTxn ?? null,
            reason: event.reason ?? null,
            deviceId: event.deviceId ?? null,
            timestamp: redacted.timestamp ?? null,
          },
          createdAt: event.timestamp ? new Date(event.timestamp) : new Date(),
        },
      });
    } catch (error) {
      const alreadyExists = await this.prisma.auditEvent
        .findUnique({ where: { id: event.eventId } })
        .catch(() => null);
      if (!alreadyExists) throw error;
    }
  }
}
