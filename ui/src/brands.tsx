import {
  siAirtable, siAtlassian, siCloudflare, siConfluence, siElevenlabs, siFirefoxbrowser, siFishaudio, siGithub, siGoogle, siGooglechrome, siGooglecolab, siGooglegemini, siHuggingface,
  siJira, siLinear, siMistralai, siNotion, siNvidia, siOllama, siOpenrouter, siSentry, siTodoist, siClaude, siClaudecode,
} from "simple-icons";
import { Icon, type IconName } from "./icons";

/** Signs of the services, from the free Simple Icons collection. */
const SIGNS: Record<string, { path: string }> = {
  airtable: siAirtable, atlassian: siAtlassian, cloudflare: siCloudflare, confluence: siConfluence, elevenlabs: siElevenlabs, firefox: siFirefoxbrowser, fish: siFishaudio, github: siGithub, googleaccount: siGoogle,
  chrome: siGooglechrome, colab: siGooglecolab, google: siGooglegemini, huggingface: siHuggingface, jira: siJira, linear: siLinear, mistral: siMistralai, notion: siNotion,
  nvidia: siNvidia, ollama: siOllama, openrouter: siOpenrouter, sentry: siSentry, todoist: siTodoist, claude: siClaude, claudecode: siClaudecode,
};
/** For what has no sign there. */
const OWN: Record<string, IconName> = { browser: "open", exa: "search", deepwiki: "library", context7: "file", freellmapi: "cloud", phone: "phone", own: "terminal", canva: "brush" };

export const Sign = ({ id, name, size = 20 }: { id: string; name: string; size?: number }) => (
  <span class="sign" aria-hidden="true">
    {SIGNS[id] ? <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor"><path d={SIGNS[id].path} /></svg>
      : OWN[id] ? <Icon name={OWN[id]} size={size} />
      : <b>{name.trim()[0]?.toUpperCase() ?? "?"}</b>}
  </span>
);
