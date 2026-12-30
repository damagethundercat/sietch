import { Eye, Layers, Palette, Play, Puzzle, Scissors, Send, SlidersHorizontal, Sparkles, WandSparkles, Wrench, type LucideIcon } from "lucide-react";
import { cardIcon, type CardIcon } from "../../lib/pluginCardActions";

const ICONS: Record<CardIcon, LucideIcon> = {
  sparkles: Sparkles, wand: WandSparkles, send: Send, layers: Layers, sliders: SlidersHorizontal, eye: Eye,
  palette: Palette, scissors: Scissors, play: Play, wrench: Wrench, puzzle: Puzzle,
};

export function CardActionIcon({ token }: { token?: string }) {
  const Icon = ICONS[cardIcon(token)];
  return <Icon size={15} />;
}
