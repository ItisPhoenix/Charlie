import type { MessageBlock } from "@rakazo/contracts";
import { typeScale } from "@rakazo/ui-tokens";
import { Text, View } from "react-native";
import { useI18n } from "../lib/i18n";
import { useMobileTokens } from "../lib/native";
import { SkillSymbol } from "./skill-symbol";

type SkillChangeBlock = Extract<MessageBlock, { kind: "skill_change" }>;

/** Durable chat card, not a system notification or a separate learning message. */
export function SkillChangeCard({ block }: { block: SkillChangeBlock }) {
  const tokens = useMobileTokens();
  const { t } = useI18n();
  return (
    <View
      testID="skill-change-card"
      accessible
      accessibilityLabel={`${block.action === "created" ? t("New skill created") : t("Skill updated")}: ${block.name}`}
      style={{
        width: "100%",
        maxWidth: 340,
        borderWidth: 1,
        borderColor: tokens.border,
        borderRadius: 18,
        backgroundColor: tokens.card,
        paddingHorizontal: 16,
        paddingVertical: 14,
        gap: 6,
      }}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <SkillSymbol size={16} />
        <Text style={{ ...typeScale.secondary, color: tokens.mutedForeground }}>
          {block.action === "created" ? t("New skill created") : t("Skill updated")}
        </Text>
      </View>
      <Text
        style={{ ...typeScale.cardTitle, color: tokens.foreground }}
        numberOfLines={3}
      >
        {block.name}
      </Text>
      {block.description ? (
        <Text style={{ ...typeScale.secondary, color: tokens.mutedForeground }}>
          {block.description}
        </Text>
      ) : null}
      <Text style={{ ...typeScale.secondary, color: tokens.mutedForeground, marginTop: 4 }}>
        {block.background ? t("Saved from background learning") : t("Saved in this space")}
      </Text>
    </View>
  );
}
