export function slackConfig(env = process.env) {
  if (!env.SLACK_SIGNING_SECRET || !env.SLACK_BOT_TOKEN) return;
  return {
    signingSecret: env.SLACK_SIGNING_SECRET,
    token: env.SLACK_BOT_TOKEN,
    baseUrl: env.SLACK_API_BASE_URL ?? "https://slack.com/api",
    appUrl: env.BETTER_AUTH_URL ?? "http://localhost:4310",
    teamId: env.SLACK_TEAM_ID,
    appId: env.SLACK_APP_ID,
  };
}

export type SlackConfig = NonNullable<ReturnType<typeof slackConfig>>;
