<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\Reactions;
use App\Core\Data\SocialCodes;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use App\Support\Refusals;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;

final class ReactionController extends Controller
{
    public function __construct(
        private readonly SocialApi $social,
        private readonly Metrics $metrics,
    ) {}

    public function paste(Request $request, string $id): RedirectResponse|JsonResponse
    {
        return $this->react($request, 'paste', $id, $id, '#reactions');
    }

    public function comment(Request $request, string $uuid): RedirectResponse|JsonResponse
    {
        $pasteId = $request->request->get('paste_id');
        if (! is_string($pasteId) || preg_match(Json::PASTE_ID, $pasteId) !== 1) {
            throw CoreFailure::notFound();
        }

        return $this->react($request, 'comment', $uuid, $pasteId, '#c-'.$uuid);
    }

    private function react(Request $request, string $target, string $id, string $pasteId, string $anchor): RedirectResponse|JsonResponse
    {
        $json = $request->expectsJson();
        $code = $request->request->get('reaction');
        $on = $request->request->get('on');
        if (! is_string($code) || ! in_array($code, SocialCodes::REACTIONS, true) || ($on !== '0' && $on !== '1')) {
            $this->metrics->increment('doxland_web_social_total', ['action' => 'react', 'result' => 'invalid']);

            return $json
                ? JsonErrors::code(422, 'invalid')
                : $this->back($request, $pasteId, $anchor, JsonErrors::message('invalid'));
        }
        $response = $this->social->react(Actor::fromRequest($request), $target, $id, $code, $on === '1');
        if ($response->ok()) {
            $reactions = Reactions::fromArray($response->json);
            if (($on === '1') !== in_array($code, $reactions->mine, true)) {
                throw CoreUnavailable::malformed('mine');
            }
            $this->metrics->increment('doxland_web_social_total', ['action' => 'react', 'result' => 'ok']);

            return $json ? response()->json($reactions->toJson()) : redirect()->to(route('paste.show', ['id' => $pasteId]).$anchor, 303);
        }
        $this->metrics->increment('doxland_web_social_total', ['action' => 'react', 'result' => 'refused']);
        if ($json) {
            return Refusals::json($response);
        }
        if (! Refusals::refusable($response)) {
            throw CoreFailure::from($response);
        }

        return $this->back($request, $pasteId, $anchor, Refusals::message($response));
    }

    private function back(Request $request, string $pasteId, string $anchor, string $message): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => 'error', 'text' => $message]);

        return redirect()->to(route('paste.show', ['id' => $pasteId]).$anchor, 303);
    }
}
