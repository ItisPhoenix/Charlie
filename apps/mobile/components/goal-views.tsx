import { useState } from "react";
import {
  ActivityIndicator,
  RefreshControl,
  ScrollView,
  StyleSheet,
  Switch,
  Text,
  View,
} from "react-native";
import { mobileTokens } from "../lib/appearance";
import type { GoalEffect, GoalNode, GoalSummary } from "../lib/goals";
import {
  canOwnerVerify,
  canReconcileRefusal,
  canRetryNode,
  goalNeedsAttention,
  goalProgressLabel,
  goalUpdatedLabel,
} from "../lib/goals";
import { useI18n } from "../lib/i18n";
import { native, useThemedStyles } from "../lib/native";
import { NativeActionButton } from "./native-action-button";
import { SettingsGroup, SettingsInputRow, SettingsRow } from "./settings-group";

export type GoalDetailContentProps = {
  goal: {
    objective: string;
    status: string;
    updatedAt: string;
    nodes: GoalNode[];
    events: Array<{ seq: number; type: string; createdAt: string }>;
  };
  busy?: boolean;
  onRefresh: () => void;
  onOpenEvidence: (runId: string) => void;
  onVerify: (node: GoalNode) => void;
  onRetry: (node: GoalNode) => void;
};

export type GoalEvidenceContentProps = {
  error?: string | null;
  evidence: {
    status: string;
    complete: boolean;
    messages: Array<{
      id: string;
      role: string;
      text: string;
      toolSteps: Array<{ label: string; succeeded: number | null; failed: number | null }>;
    }>;
    effects: GoalEffect[];
    artifacts: Array<{ id: string; name: string; previewable: boolean }>;
  };
  busy?: boolean;
  onRefresh: () => void;
  onOlder?: () => void;
  onPreview: (artifactId: string) => void;
  onFull: (artifactId: string) => void;
  onReconcile: (effect: GoalEffect) => void;
  preview?: { name: string; text: string; truncated?: boolean } | null;
};

/** Owner-facing goal index. Every row opens a native detail screen. */
export function GoalListContent({
  goals,
  busy,
  error,
  onRefresh,
  onOpen,
}: {
  goals: GoalSummary[];
  busy?: boolean;
  error?: string | null;
  onRefresh: () => void;
  onOpen: (goalId: string) => void;
}) {
  const { t } = useI18n();
  const styles = useThemedStyles(createStyles);
  if (error && !goals.length)
    return (
      <StateView busy={false} message={error} actionLabel={t("Try again")} onAction={onRefresh} />
    );
  if (!goals.length && busy)
    return <StateView busy message={t("Loading goals")} actionLabel="" onAction={onRefresh} />;
  if (!goals.length)
    return (
      <StateView
        busy={false}
        message={t("No goals yet.")}
        actionLabel={t("Refresh")}
        onAction={onRefresh}
      />
    );
  return (
    <ScrollView
      contentContainerStyle={styles.content}
      refreshControl={
        <RefreshControl
          refreshing={Boolean(busy)}
          onRefresh={onRefresh}
          tintColor={mobileTokens().primary}
        />
      }
    >
      <SettingsGroup label={t("Goals")}>
        {goals.map((goal) => (
          <SettingsRow
            key={goal.id}
            title={goal.objective}
            detail={`${goalProgressLabel(goal)} · ${goalUpdatedLabel(goal.updatedAt)}`}
            value={goalNeedsAttention(goal) ? t("Needs attention") : undefined}
            accessibilityRole="button"
            onPress={() => onOpen(goal.id)}
          />
        ))}
      </SettingsGroup>
    </ScrollView>
  );
}

function StateView({
  busy,
  message,
  actionLabel,
  onAction,
}: {
  busy: boolean;
  message: string;
  actionLabel: string;
  onAction: () => void;
}) {
  const styles = useThemedStyles(createStyles);
  return (
    <View style={styles.state}>
      {busy ? (
        <ActivityIndicator color={native.secondaryLabel} />
      ) : (
        <>
          <Text style={styles.message}>{message}</Text>
          <NativeActionButton
            label={actionLabel}
            variant="text"
            prominence="secondary"
            onPress={onAction}
          />
        </>
      )}
    </View>
  );
}

/** Goal detail: progress, tasks with dependencies and specialists, history and owner actions. */
export function GoalDetailContent({
  goal,
  busy,
  onRefresh,
  onOpenEvidence,
  onVerify,
  onRetry,
}: GoalDetailContentProps) {
  const { t } = useI18n();
  const styles = useThemedStyles(createStyles);
  const [expanded, setExpanded] = useState<string | null>(null);
  return (
    <ScrollView
      contentContainerStyle={styles.content}
      refreshControl={
        <RefreshControl
          refreshing={Boolean(busy)}
          onRefresh={onRefresh}
          tintColor={mobileTokens().primary}
        />
      }
    >
      <View style={styles.summary}>
        <Text style={styles.status} accessibilityLabel={t("Goal status")}>
          {goalProgressLabel({
            ...goal,
            id: "",
            updatedAt: goal.updatedAt,
            needsAttention: goal.status === "paused",
          })}
        </Text>
        <Text style={styles.muted}>{goalUpdatedLabel(goal.updatedAt)}</Text>
      </View>
      <SettingsGroup label={t("Tasks")}>
        {goal.nodes.map((node) => (
          <View key={node.key}>
            <SettingsRow
              title={`${node.key} · ${t(node.status)}`}
              detail={[
                t("Specialist: {name}", {
                  name: node.assigneeName ?? node.assigneeBotId ?? t("Unassigned"),
                }),
                node.dependsOn?.length
                  ? t("Depends on: {keys}", { keys: node.dependsOn.join(", ") })
                  : null,
                t("Generation {generation}", { generation: node.generation }),
                t("Criteria: {criteria}", { criteria: node.criteria || t("None") }),
              ]
                .filter(Boolean)
                .join("\n")}
              value={canOwnerVerify(node) ? t("Needs verification") : undefined}
              accessibilityRole="button"
              accessibilityLabel={`${node.key}, ${node.status}`}
              onPress={() => setExpanded((current) => (current === node.key ? null : node.key))}
            />
            {expanded === node.key ? (
              <View style={styles.expanded}>
                <Text style={styles.muted}>{node.prompt}</Text>
                {canOwnerVerify(node) ? (
                  <NativeActionButton label={t("Review evidence")} onPress={() => onVerify(node)} />
                ) : null}
                {canRetryNode(node) ? (
                  <NativeActionButton
                    label={t("Retry task")}
                    prominence="secondary"
                    onPress={() => onRetry(node)}
                  />
                ) : null}
                {node.runId ? (
                  <NativeActionButton
                    label={t("Inspect run evidence")}
                    variant="text"
                    prominence="secondary"
                    onPress={() => onOpenEvidence(node.runId as string)}
                  />
                ) : null}
              </View>
            ) : null}
          </View>
        ))}
      </SettingsGroup>
      <SettingsGroup label={t("History")}>
        {goal.events.map((event) => (
          <SettingsRow
            key={event.seq}
            title={event.type}
            detail={goalUpdatedLabel(event.createdAt)}
          />
        ))}
      </SettingsGroup>
    </ScrollView>
  );
}

/** Persisted Run evidence: actual summaries, external effects and artifacts. */
export function GoalEvidenceContent({
  evidence,
  error,
  busy,
  onRefresh,
  onOlder,
  onPreview,
  onFull,
  onReconcile,
  preview,
}: GoalEvidenceContentProps) {
  const { t } = useI18n();
  const styles = useThemedStyles(createStyles);
  return (
    <ScrollView
      contentContainerStyle={styles.content}
      refreshControl={
        <RefreshControl
          refreshing={Boolean(busy)}
          onRefresh={onRefresh}
          tintColor={mobileTokens().primary}
        />
      }
    >
      {error ? (
        <Text style={styles.warning} accessibilityRole="alert">
          {error}
        </Text>
      ) : null}
      {!evidence.complete ? (
        <Text style={styles.warning} accessibilityRole="alert">
          {t("Some evidence is missing or truncated. Owner verification is unavailable.")}
        </Text>
      ) : null}
      <SettingsGroup label={t("Output")}>
        {evidence.messages.map((message) => (
          <View key={message.id} style={styles.entry}>
            <Text style={styles.muted}>{message.role}</Text>
            <Text style={styles.body}>{message.text}</Text>
            {message.toolSteps.map((step, index) => (
              <Text key={`${message.id}-${index}`} style={styles.muted}>
                {`${step.label}: ${step.succeeded ?? 0} succeeded, ${step.failed ?? 0} failed`}
              </Text>
            ))}
          </View>
        ))}
      </SettingsGroup>
      <SettingsGroup label={t("External effects")}>
        {evidence.effects.map((effect) => (
          <View key={effect.id} style={styles.entry}>
            <SettingsRow title={effect.outcome} detail={effect.summary} />
            <Text style={styles.muted}>{effect.operationSummary}</Text>
            {canReconcileRefusal(effect) ? (
              <NativeActionButton
                label={t("Reconcile refusal")}
                variant="text"
                prominence="secondary"
                onPress={() => onReconcile(effect)}
              />
            ) : null}
          </View>
        ))}
      </SettingsGroup>
      <SettingsGroup label={t("Artifacts")}>
        {evidence.artifacts.map((artifact) => (
          <View key={artifact.id} style={styles.entry}>
            <Text style={styles.body}>{artifact.name}</Text>
            <View style={styles.actions}>
              <NativeActionButton
                label={t("Preview")}
                variant="text"
                prominence="secondary"
                disabled={!artifact.previewable}
                onPress={() => onPreview(artifact.id)}
              />
              <NativeActionButton
                label={t("Full text")}
                variant="text"
                prominence="secondary"
                disabled={!artifact.previewable}
                onPress={() => onFull(artifact.id)}
              />
            </View>
          </View>
        ))}
      </SettingsGroup>
      {preview ? (
        <View style={styles.entry}>
          <Text style={styles.muted}>{preview.name}</Text>
          <Text style={styles.body}>{preview.text}</Text>
          {preview.truncated ? (
            <Text style={styles.warning} accessibilityRole="alert">
              {t("Preview truncated. Open the full text before verifying.")}
            </Text>
          ) : null}
        </View>
      ) : null}
      {onOlder ? (
        <NativeActionButton
          label={t("Older evidence")}
          variant="text"
          prominence="secondary"
          onPress={onOlder}
        />
      ) : null}
    </ScrollView>
  );
}

/** Explicit owner confirmation with the written summary required by the server. */
export function GoalReviewForm({
  busy,
  summary,
  inspected,
  error,
  onSummary,
  onInspected,
  onSubmit,
}: {
  busy?: boolean;
  summary: string;
  inspected: boolean;
  error?: string | null;
  onSummary: (value: string) => void;
  onInspected: (value: boolean) => void;
  onSubmit: () => void;
}) {
  const { t } = useI18n();
  const styles = useThemedStyles(createStyles);
  return (
    <View style={styles.content}>
      <SettingsInputRow
        multiline
        accessible
        accessibilityLabel={t("Written evidence summary")}
        placeholder={t("What did you check in the evidence?")}
        value={summary}
        onChangeText={onSummary}
      />
      <SettingsRow
        title={t("I inspected the evidence")}
        accessibilityRole="checkbox"
        accessibilityState={{ checked: inspected }}
        onPress={() => onInspected(!inspected)}
        trailing={
          <Switch
            accessible
            accessibilityLabel={t("I inspected the evidence")}
            value={inspected}
            onValueChange={onInspected}
          />
        }
      />
      {error ? (
        <Text style={styles.warning} accessibilityRole="alert">
          {error}
        </Text>
      ) : null}
      <NativeActionButton
        label={t("Verify task")}
        busy={busy}
        disabled={!inspected || summary.trim().length < 80}
        onPress={onSubmit}
      />
    </View>
  );
}

/** Audited refusal reconciliation, bound to the evidence digest shown to the owner. */
export function GoalRefusalForm({
  busy,
  note,
  confirmed,
  error,
  onNote,
  onConfirmed,
  onSubmit,
}: {
  busy?: boolean;
  note: string;
  confirmed: boolean;
  error?: string | null;
  onNote: (value: string) => void;
  onConfirmed: (value: boolean) => void;
  onSubmit: () => void;
}) {
  const { t } = useI18n();
  const styles = useThemedStyles(createStyles);
  return (
    <View style={styles.content}>
      <SettingsInputRow
        multiline
        accessible
        accessibilityLabel={t("Reconciliation note")}
        placeholder={t("Why was this work not executed?")}
        value={note}
        onChangeText={onNote}
      />
      <SettingsRow
        title={t("I confirm this refusal was reviewed")}
        accessibilityRole="checkbox"
        accessibilityState={{ checked: confirmed }}
        onPress={() => onConfirmed(!confirmed)}
        trailing={
          <Switch
            accessible
            accessibilityLabel={t("I confirm this refusal was reviewed")}
            value={confirmed}
            onValueChange={onConfirmed}
          />
        }
      />
      {error ? (
        <Text style={styles.warning} accessibilityRole="alert">
          {error}
        </Text>
      ) : null}
      <NativeActionButton
        label={t("Reconcile refusal")}
        busy={busy}
        disabled={!confirmed || note.trim().length < 20}
        onPress={onSubmit}
      />
    </View>
  );
}

function createStyles() {
  return StyleSheet.create({
    content: { gap: 12, padding: 16 },
    state: { flex: 1, alignItems: "center", justifyContent: "center", gap: 16, padding: 24 },
    summary: { gap: 4, paddingHorizontal: 4 },
    status: { fontSize: 17, fontWeight: "600", color: native.label },
    muted: { fontSize: 13, color: native.secondaryLabel },
    body: { fontSize: 15, color: native.label },
    warning: { color: mobileTokens().destructive, fontSize: 14 },
    entry: { gap: 4, paddingVertical: 8, paddingHorizontal: 16 },
    expanded: { gap: 8, paddingHorizontal: 16, paddingBottom: 12 },
    actions: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
    message: { color: native.secondaryLabel, fontSize: 15, textAlign: "center" },
  });
}
