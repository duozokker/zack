# Web app, REST API and MCP server in one image. Migrations run at startup.
FROM node:24-slim AS cli-build
RUN apt-get update && apt-get install -y --no-install-recommends git && rm -rf /var/lib/apt/lists/*
RUN npm install --global bun@1.4.4
WORKDIR /app
COPY package.json bun.lock ./
COPY apps/web/package.json apps/web/
COPY packages/core/package.json packages/core/
COPY packages/cli/package.json packages/cli/
COPY packages/client/package.json packages/client/
COPY packages/i18n/package.json packages/i18n/
RUN bun install --frozen-lockfile
COPY . .
ARG ZACK_CLI_PACKAGE_NAME
ARG ZACK_GIT_SHA
ARG RAILWAY_GIT_COMMIT_SHA
RUN bun --filter @zack/cli build

FROM cli-build AS web-build
RUN bun --filter @zack/web build

FROM node:24-slim AS runner
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates gosu tini && rm -rf /var/lib/apt/lists/*
RUN npm install --global @anthropic-ai/claude-code@2.1.337 @openai/codex@0.174.0 @google/gemini-cli@0.72.1
COPY --from=cli-build /app/packages/cli/dist/zack*.mjs /opt/zack/
RUN find /opt/zack -maxdepth 1 -name 'zack-*.mjs' -exec mv '{}' /opt/zack/zack.mjs \; && \
    mkdir -p /worker && chown node:node /worker
COPY --chmod=755 scripts/runner-entrypoint.sh /opt/zack/entrypoint
COPY LICENSE /opt/zack/LICENSE
COPY apps/web/public/third-party-notices.txt /opt/zack/THIRD_PARTY_NOTICES.txt
ENV HOME=/worker XDG_STATE_HOME=/worker/state ZACK_RUNNER_CONFIG=/worker/runner.json ZACK_RUNNER_IMMUTABLE=1
WORKDIR /worker
USER node
ENTRYPOINT ["/usr/bin/tini", "--", "/opt/zack/entrypoint"]
CMD ["runner", "start"]

FROM node:24-slim
ENV NODE_ENV=production
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=web-build /app/apps/web/.output ./.output
COPY --from=cli-build /app/packages/cli/dist ./cli-dist
COPY LICENSE ./LICENSE
ENV ZACK_CLI_DIST=/app/cli-dist
USER node
EXPOSE 3000
CMD ["node", ".output/server/index.mjs"]
