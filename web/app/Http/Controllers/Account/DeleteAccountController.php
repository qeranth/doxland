<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\AccountEraser;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Actor;
use App\Http\Controllers\Controller;
use App\Pay\PayClient;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class DeleteAccountController extends Controller
{
    public const ERASED_FLASH = 'doxland.erased';

    public const PAYMENT_PENDING = 'payments.pending';

    public function __construct(
        private readonly AccountEraser $eraser,
        private readonly PayClient $pay,
    ) {}

    public function show(Request $request): View
    {
        $user = CurrentUser::of($request);

        $erased = $request->session()->get(self::ERASED_FLASH);
        $eraseCheck = $this->pay->eraseCheck(Actor::fromRequest($request), $user->id);

        return view('account.delete', [
            'user' => $user,
            'blocked' => $this->eraser->blockReason($user) ?? ($eraseCheck->blocking ? self::PAYMENT_PENDING : null),
            'eraseCheck' => $eraseCheck,
            'erased' => is_array($erased) && is_int($erased['pastes'] ?? null) && is_bool($erased['done'] ?? null)
                ? ['pastes' => $erased['pastes'], 'done' => $erased['done']]
                : null,
        ]);
    }

    public function destroy(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $blocked = $this->eraser->blockReason($user);
        if ($blocked !== null) {
            return $this->back(Text::get('account.delete.'.$blocked));
        }
        if (FormInput::string($request, 'username', 64) !== $user->username || ! FormInput::confirmed($request)) {
            return $this->back(Text::get('account.delete.confirm_required'));
        }
        if ($this->eraser->paymentsBlock($request, $user)) {
            return $this->back(Text::get('account.delete.'.self::PAYMENT_PENDING));
        }
        $result = $this->eraser->erase($request, $user);
        if ($result->paymentPending) {
            $request->session()->flash(self::ERASED_FLASH, ['pastes' => $result->deleted, 'done' => false]);

            return $this->back(Text::get('account.delete.'.self::PAYMENT_PENDING));
        }
        if ($result->retryAfter !== null || $result->stuck) {
            $request->session()->flash(self::ERASED_FLASH, ['pastes' => $result->deleted, 'done' => false]);
        }
        if ($result->retryAfter !== null) {
            return $this->back(Text::get('account.delete.in_progress', [
                'deleted' => $result->deleted,
                'minutes' => (int) ceil($result->retryAfter / 60),
            ]));
        }
        if ($result->stuck) {
            return $this->back(Text::get('account.delete.stuck'));
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.delete.done')]);

        return redirect()->route('home', [], 303);
    }

    private function back(string $message): RedirectResponse
    {
        return redirect()->route('account.delete', [], 303)->withErrors(['delete' => $message]);
    }
}
