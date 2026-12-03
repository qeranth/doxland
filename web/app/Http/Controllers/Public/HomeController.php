<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\DiscoverHome;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use App\Core\Data\Pick;
use App\Core\Data\PowChallenge;
use App\Core\DiscoveryApi;
use App\Core\PowChallenges;
use App\Core\PrefetchRefused;
use App\Core\Ranks;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\BlockCache;
use App\Support\FormTokens;
use App\Support\Nav\Nav;
use App\Support\Typed;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\Log;

final class HomeController extends Controller
{
    public const STAFF_NOTES = 3;

    public function __construct(
        private readonly CoreClient $core,
        private readonly SocialApi $social,
        private readonly Ranks $ranks,
        private readonly PowChallenges $pow,
        private readonly FormTokens $tokens,
        private readonly DiscoveryApi $discovery,
        private readonly BlockCache $blocks,
    ) {}

    public function __invoke(Request $request): Response
    {
        $actor = Actor::fromRequest($request);
        $tier = $this->ranks->tierFor($request->session(), $actor);
        if ($tier->pow && Nav::prefetch($request)) {
            throw new PrefetchRefused;
        }
        $parts = $this->core->concurrently([
            'home' => fn (): DiscoverHome => $this->home($actor),
            'staffNotes' => fn (): array => $this->staffNotes($actor),
            'today' => fn (): ?Pick => $this->today($actor),
            'challenge' => fn (): ?PowChallenge => $tier->pow ? $this->challenge($actor) : null,
        ]);
        SecurityHeaders::allowCryptoWorker($request);

        return response()->view('home', [
            'home' => Typed::of($parts['home'], DiscoverHome::class),
            'staffNotes' => Typed::listOf($parts['staffNotes'], PasteMeta::class),
            'today' => Typed::nullable($parts['today'], Pick::class),
            'contentMax' => $tier->contentBytes,
            'powRequired' => $tier->pow,
            'expiries' => $tier->expiries,
            'formToken' => $this->tokens->issue('paste'),
            'challenge' => Typed::nullable($parts['challenge'], PowChallenge::class),
        ]);
    }

    private function challenge(Actor $actor): ?PowChallenge
    {
        try {
            return $this->pow->issue('paste', $actor);
        } catch (CoreUnavailable|CoreFailure) {
            return null;
        }
    }

    private function home(Actor $actor): DiscoverHome
    {
        try {
            return $this->social->home($actor);
        } catch (CoreUnavailable|CoreFailure $failure) {
            Log::warning('home discovery unavailable', ['event' => 'home_discovery_unavailable', 'error_kind' => $failure::class]);

            return DiscoverHome::empty();
        }
    }

    private function today(Actor $actor): ?Pick
    {
        try {
            return $this->discovery->today($actor, null);
        } catch (CoreUnavailable|CoreFailure $failure) {
            Log::warning('home paste of the day unavailable', ['event' => 'home_today_unavailable', 'error_kind' => $failure::class]);

            return null;
        }
    }

    /** @return list<PasteMeta> */
    private function staffNotes(Actor $actor): array
    {
        try {
            $load = function () use ($actor): array {
                $response = $this->core->get('/feed/home', [], $actor);
                if (! $response->ok()) {
                    throw CoreUnavailable::status($response->status);
                }

                return ['pinned' => Json::list($response->json, 'pinned')];
            };
            $feed = $actor->isUser() ? $load() : $this->blocks->remember('staff_notes', 'home', $load);
            $pinned = PasteMeta::listFrom(Json::list($feed, 'pinned'));
        } catch (CoreUnavailable $failure) {
            Log::warning('home staff notes unavailable', ['event' => 'home_staff_notes_unavailable', 'error_kind' => $failure::class]);

            return [];
        }
        $notes = [];
        foreach ($pinned as $paste) {
            if ($paste->pinned && $paste->isListable() && ! $paste->isProtected() && count($notes) < self::STAFF_NOTES) {
                $notes[] = $paste;
            }
        }

        return $notes;
    }
}
