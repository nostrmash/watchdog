#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$DOCKER_LOG"

amd_index=sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
arm_manifest=sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
amd_manifest=sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc
attestation=sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd

test "$1 $2" = 'buildx imagetools'
case "$3" in
  create) exit 0 ;;
  inspect) shift 3 ;;
  *) exit 1 ;;
esac

case "$1" in
  --raw)
    case "$2" in
      *@"$amd_index")
        printf '{"manifests":[{"digest":"%s","platform":{"os":"linux","architecture":"amd64"}},{"digest":"%s","platform":{"os":"unknown","architecture":"unknown"}}]}\n' \
          "$amd_manifest" "$attestation"
        ;;
      *@"$arm_manifest")
        printf '{"config":{"digest":"%s"}}\n' "$attestation"
        ;;
      ghcr.io/nostrmash/watchdog:0.4.0|ghcr.io/nostrmash/watchdog:v0.4.0)
        if [ "${TAG_PRESENT:-}" != 1 ] && [ "${TAG_DIFFERENT:-}" != 1 ] && ! grep -q 'imagetools create' "$DOCKER_LOG"; then
          echo 'manifest unknown' >&2
          exit 1
        fi
        if [ "${TAG_DIFFERENT:-}" = 1 ]; then
          amd_manifest=$attestation
        fi
        printf '{"manifests":[{"digest":"%s","platform":{"os":"linux","architecture":"amd64"}},{"digest":"%s","platform":{"os":"linux","architecture":"arm64"}},{"digest":"%s","platform":{"os":"unknown","architecture":"unknown"}}]}\n' \
          "$amd_manifest" "$arm_manifest" "$attestation"
        ;;
      *) exit 1 ;;
    esac
    ;;
  --format)
    test "$2" = '{{json .Image}}'
    case "$3" in
      *@"$amd_manifest") arch=amd64 ;;
      *@"$arm_manifest") arch=${ARM_ARCHITECTURE:-arm64} ;;
      *) exit 1 ;;
    esac
    printf '{"os":"linux","architecture":"%s","config":{"Labels":{"org.opencontainers.image.revision":"%s"}}}\n' \
      "$arch" "${IMAGE_REVISION:-$EXPECTED_SHA}"
    ;;
  ghcr.io/nostrmash/watchdog:0.4.0)
    printf 'Name: %s\n' "$1"
    ;;
  *) exit 1 ;;
esac
