# Landing-page image for Railway. Bundles installers into the image at
# build time so downloads never leave our own domain.
#
# When a Dockerfile is present at the repo root, Railway uses it directly
# and skips Railpack auto-detection entirely.

FROM node:20-alpine

WORKDIR /app

# curl is used only during build to fetch installers from GitHub Releases.
RUN apk add --no-cache curl

COPY landing ./landing

# ─── Installer manifest ─────────────────────────────────────────
# Bump these when a new release ships. Missing files are ignored — the
# landing page's /api/downloads endpoint only surfaces what actually
# landed in landing/downloads/, so the corresponding button on the site
# lights up automatically the moment the file is present.

# Cache-bust key. Docker caches the `RUN curl ...` layer based on the
# Dockerfile text + ARG defaults. The automated "redeploy" commit alone
# cannot invalidate that layer (empty commits don't change Dockerfile
# text), so a stale build can keep serving the fallback forever. Bumping
# this value together with the release version guarantees a fresh curl.
ARG RELEASE_TAG=v3.1.1

# Mac: the newest release first. Until that DMG is uploaded to its GitHub
# release, the previous one is bundled instead so the site never loses its
# download. The page reads the version from the file name and only drops
# its "coming soon" banner once a 3.x installer is actually served.
ARG MAC_URL=https://github.com/jangirpiyush008-hash/cleanup/releases/download/v3.1.1/MacCleanup-3.1.1-universal.dmg
ARG MAC_FALLBACK_URL=https://github.com/jangirpiyush008-hash/cleanup/releases/download/v3.0.2/MacCleanup-3.0.2-universal.dmg
ARG WIN_URL=https://github.com/jangirpiyush008-hash/cleanup/releases/download/v0.2.0/MacCleanup-v0.2.0-x64-setup.exe
ARG APK_URL=https://github.com/jangirpiyush008-hash/cleanup/releases/download/v0.2.0/MacCleanup-v0.2.0-universal.apk

RUN echo "release-tag-key: v3.1.1-run49904949765" && mkdir -p landing/downloads && \
    ( curl -fsSL "$MAC_URL" -o "landing/downloads/$(basename "$MAC_URL")" && echo "✓ Mac" ) || \
    ( rm -f "landing/downloads/$(basename "$MAC_URL")"; \
      curl -fsSL "$MAC_FALLBACK_URL" -o "landing/downloads/$(basename "$MAC_FALLBACK_URL")" && echo "✓ Mac (fallback: previous release)" ) || \
    ( rm -f "landing/downloads/$(basename "$MAC_FALLBACK_URL")"; echo "· Mac asset not yet published" ) && \
    ( curl -fsSL "$WIN_URL" -o "landing/downloads/$(basename "$WIN_URL")" && echo "✓ Windows"    ) || echo "· Windows asset not yet published" && \
    ( curl -fsSL "$APK_URL" -o "landing/downloads/$(basename "$APK_URL")" && echo "✓ Android"    ) || echo "· Android asset not yet published" && \
    ls -lh landing/downloads/

ENV NODE_ENV=production
EXPOSE 3000

CMD ["node", "landing/server.js"]
