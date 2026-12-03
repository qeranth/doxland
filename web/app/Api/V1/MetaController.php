<?php

declare(strict_types=1);

namespace App\Api\V1;

use App\Api\Operations;
use App\Api\Respond;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\PasteMeta;
use App\Core\Data\RankTier;
use App\Core\EventsApi;
use App\Core\PowChallenges;
use App\Core\Ranks;
use App\Http\Controllers\Account\UploadController;
use App\Http\Middleware\RequireMessages;
use App\Support\I18n\Locale;
use App\Support\I18n\Locales;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final readonly class MetaController
{
    public const MESSAGE_PHOTOS = 4;

    public function __construct(
        private Locales $locales,
        private Ranks $ranks,
    ) {}

    public function config(Request $request): JsonResponse|Response
    {
        try {
            $tiers = array_map(self::tier(...), $this->ranks->tiers(Actor::anonymous((string) $request->ip())));
        } catch (CoreUnavailable|CoreFailure) {
            $tiers = null;
        }

        return Respond::cached($request, [
            'version' => Operations::VERSION,
            'locales' => array_map(static fn (Locale $locale): array => ['code' => $locale->code, 'native' => $locale->native, 'dir' => $locale->dir], array_values($this->locales->all())),
            'default_locale' => config()->string('doxland.fallback_locale'),
            'switches' => [
                'messages' => RequireMessages::on(),
                'public_photos' => UploadController::publicPhotos(),
                'events' => EventsApi::on(),
            ],
            'limits' => [
                'tiers' => $tiers,
                'photos_per_paste' => PasteMeta::MAX_PHOTOS,
                'photos_per_message' => self::MESSAGE_PHOTOS,
                'upload_bytes' => ['e2e' => UploadController::MAX_DECLARED, 'public' => UploadController::MAX_PUBLIC],
            ],
            'pow_scopes' => PowChallenges::SCOPES,
        ], Respond::PRIVATE_MINUTE);
    }

    /** @return array<string, mixed> */
    private static function tier(RankTier $tier): array
    {
        return [
            'tier' => $tier->tier,
            'content_bytes' => $tier->contentBytes,
            'expiries' => $tier->expiries,
            'default_expiry' => $tier->defaultExpiry,
            'pow' => $tier->pow,
            'revisions' => $tier->revisions,
            'collections' => $tier->collections,
            'collection_items' => $tier->collectionItems,
            'bio_chars' => $tier->bioChars,
            'pins' => $tier->pins,
        ];
    }
}
