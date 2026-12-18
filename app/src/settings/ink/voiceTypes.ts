export interface VoiceView {
  id: string;
  name: string;
  language: string;
  language_name: string;
}

export interface VoiceGroupView {
  name: string;
  language: string;
  language_name: string;
  voices: VoiceView[];
}
