<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\Ids;
use App\Core\MessagesApi;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\Metrics;
use App\Support\Nav\Nav;
use App\Support\Refusals;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class MessageSettingsController extends Controller
{
    public function __construct(
        private readonly MessagesApi $messages,
        private readonly Metrics $metrics,
    ) {}

    public function show(Request $request): Response
    {
        $actor = Actor::fromRequest($request);
        $identity = $this->messages->identity($actor);
        SecurityHeaders::allowCryptoWorker($request);
        Nav::classify($request, 'protected');

        return response()->view('account.messages', [
            'settings' => ['who' => $this->messages->settings($actor), 'choices' => MessagesApi::WHO],
            'devices' => $identity->devices ?? [],
            'identity' => $identity === null ? null : ['aik_version' => $identity->aikVersion, 'roster_version' => $identity->rosterVersion],
            'cryptoWorker' => true,
        ]);
    }

    public function save(Request $request): RedirectResponse
    {
        $who = $request->request->get('who');
        if (! is_string($who) || ! in_array($who, MessagesApi::WHO, true)) {
            return redirect()->route('account.messages', [], 303)->withErrors(['who' => Text::code('invalid')]);
        }
        $response = $this->messages->saveSettings(Actor::fromRequest($request), $who);
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_messages_total', ['action' => 'settings', 'result' => 'refused']);
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return redirect()->route('account.messages', [], 303)->withErrors(['who' => Refusals::message($response)]);
        }
        $this->metrics->increment('doxland_web_messages_total', ['action' => 'settings', 'result' => 'saved']);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('account.messages', [], 303);
    }

    public function removeDevice(Request $request, string $uuid): RedirectResponse
    {
        if ($request->request->get('confirm') !== '1') {
            return redirect()->route('account.messages', [], 303);
        }
        $response = $this->messages->removeDevice(Actor::fromRequest($request), Ids::uuid($uuid));
        if (! $response->ok() && $response->status !== 404) {
            $this->metrics->increment('doxland_web_messages_total', ['action' => 'remove_device', 'result' => 'refused']);
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return redirect()->route('account.messages', [], 303)->withErrors(['devices' => Refusals::message($response)]);
        }
        $this->metrics->increment('doxland_web_messages_total', ['action' => 'remove_device', 'result' => 'removed']);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('account.messages', [], 303);
    }
}
