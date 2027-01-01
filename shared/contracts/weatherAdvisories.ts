export interface WeatherAdvisory {
  id: string;
  event: string;
  headline: string;
  area: string;
  description: string;
  instruction: string | null;
  severity: string;
  urgency: string;
  certainty: string;
  sentAt: string;
  effectiveAt: string;
  expiresAt: string;
  displayUntil: string;
  onsetAt: string | null;
  endsAt: string | null;
  url: string | null;
  relevance: {
    crossing: boolean;
    terminalIds: string[];
  };
}

interface WeatherAdvisoriesSource {
  source: "nws";
  departingId: string;
  arrivingId: string;
}

export interface CurrentWeatherAdvisories extends WeatherAdvisoriesSource {
  status: "current";
  checkedAt: string;
  freshUntil: string;
  sourceUpdatedAt: string | null;
  advisories: WeatherAdvisory[];
}

export interface UnavailableWeatherAdvisories extends WeatherAdvisoriesSource {
  status: "unavailable";
  reason: "source-unavailable" | "incomplete" | "coverage-unavailable";
  lastCheckedAt: string | null;
}

export type RouteWeatherAdvisories =
  CurrentWeatherAdvisories | UnavailableWeatherAdvisories;
