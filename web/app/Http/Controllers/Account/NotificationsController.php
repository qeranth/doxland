<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\NotificationPrefs;
use App\Core\Data\SocialCodes;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Support\Refusals;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class NotificationsController extends Controller
{
    public function __construct(private readonly SocialApi $social) {}

    public function show(Request $request): Response
    {
        return response()->view('account.notifications', [
            'prefs' => $this->social->prefs(Actor::fromRequest($request)),
            'types' => SocialCodes::SWITCHABLE_TYPES,
        ]);
    }

    public function update(Request $request): RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $site = self::types($request->request->all()['site'] ?? []);
        $telegram = self::types($request->request->all()['telegram'] ?? []);
        if ($site === null || $telegram === null) {
            return redirect()->route('account.notifications', [], 303)->withErrors(['site' => Text::code('invalid')]);
        }
        $current = $this->social->prefs($actor);
        $response = $this->social->savePrefs($actor, $site, $current->telegramLinked ? $telegram : $current->telegram);
        if (! $response->ok()) {
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return redirect()->route('account.notifications', [], 303)->withErrors(['site' => Refusals::message($response)]);
        }
        $saved = NotificationPrefs::fromArray($response->json);
        if ($saved->site !== SocialCodes::subset($site, SocialCodes::SWITCHABLE_TYPES)) {
            throw CoreUnavailable::malformed('site');
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('account.notifications', [], 303);
    }

    /** @return list<string>|null */
    private static function types(mixed $values): ?array
    {
        if (! is_array($values) || ! array_is_list($values) || count($values) > count(SocialCodes::SWITCHABLE_TYPES)) {
            return null;
        }
        foreach ($values as $value) {
            if (! is_string($value) || ! in_array($value, SocialCodes::SWITCHABLE_TYPES, true)) {
                return null;
            }
        }

        return SocialCodes::subset($values, SocialCodes::SWITCHABLE_TYPES);
    }
}
