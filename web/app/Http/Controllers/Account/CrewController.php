<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CrewsApi;
use App\Http\Controllers\Controller;
use App\Support\Metrics;
use App\Support\Refusals;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class CrewController extends Controller
{
    public function __construct(
        private readonly CrewsApi $crews,
        private readonly Metrics $metrics,
    ) {}

    public function show(Request $request): Response
    {
        $account = $this->crews->account(Actor::fromRequest($request));

        return response()->view('account.crew', [
            'crew' => $account->crew,
            'invites' => $account->invites,
            'request' => $account->request,
            'invitesEnabled' => $account->invitesEnabled,
        ]);
    }

    public function save(Request $request): RedirectResponse
    {
        $value = $request->request->get('invites', '0');
        if ($value !== '0' && $value !== '1') {
            return redirect()->route('account.crew', [], 303)->withErrors(['invites' => Text::code('invalid')]);
        }
        $response = $this->crews->saveInvites(Actor::fromRequest($request), $value === '1');
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_crews_total', ['action' => 'invites_setting', 'result' => 'refused']);
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return redirect()->route('account.crew', [], 303)->withErrors(['invites' => Refusals::message($response)]);
        }
        $this->metrics->increment('doxland_web_crews_total', ['action' => 'invites_setting', 'result' => 'saved']);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('account.crew', [], 303);
    }
}
