<?php

declare(strict_types=1);

namespace App\Auth;

use App\Core\Actor;
use App\Core\Admin\AccountApi;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Keyd\Domain;
use App\Models\User;
use App\Pay\PayClient;
use App\Pay\PayUnavailable;
use App\Support\Deadline;
use App\Support\Internal\ServiceRefusal;
use App\Telegram\TgClient;
use App\Telegram\TgUnavailable;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;

final readonly class AccountEraser
{
    public const BATCH = 500;

    public const MAX_CALLS = 40;

    public const DEADLINE_RESERVE_MS = 3000;

    public function __construct(
        private AccountApi $account,
        private Authenticator $authenticator,
        private Deadline $deadline,
        private PayClient $pay,
        private TgClient $telegram,
    ) {}

    public function paymentsBlock(Request $request, User $user): bool
    {
        return $this->pay->eraseCheck(Actor::fromRequest($request), $user->id)->blocking;
    }

    public function blockReason(User $user): ?string
    {
        if ($user->isStaff()) {
            return 'blocked_staff';
        }
        $row = DB::selectOne(
            <<<'SQL'
                SELECT EXISTS (SELECT 1 FROM admin_audit WHERE actor_id = ?)
                    OR EXISTS (SELECT 1 FROM users WHERE banned_by = ?) AS referenced
                SQL,
            [$user->id, $user->id],
        );

        return is_object($row) && ($row->referenced ?? false) === true ? 'blocked_history' : null;
    }

    public function erase(Request $request, User $user): ErasureResult
    {
        $actor = Actor::fromRequest($request);
        $deleted = 0;
        for ($call = 0; $call < self::MAX_CALLS; $call++) {
            if ($this->deadline->remainingMs() < self::DEADLINE_RESERVE_MS) {
                return new ErasureResult($deleted, 1, false);
            }
            try {
                $response = $this->account->erase($actor, self::BATCH);
            } catch (CoreUnavailable $exception) {
                if ($deleted > 0) {
                    return new ErasureResult($deleted, max(1, $exception->retryAfter), false);
                }

                throw $exception;
            }
            if ($response->status === 429) {
                return new ErasureResult($deleted, max(1, $response->retryAfter() ?? 60), false);
            }
            if ($response->status !== 200) {
                throw CoreFailure::from($response);
            }
            $report = $response->json;
            $deleted += Json::int($report, 'pastes_deleted', 0, self::BATCH);
            $left = Json::int($report, 'pastes_left');
            $done = Json::bool($report, 'done');
            if ($done) {
                if ($left !== 0) {
                    throw CoreUnavailable::malformed('pastes_left');
                }
                Log::info('account erased', [
                    'event' => 'account_erase',
                    'pastes' => $deleted,
                    'comments' => Json::int($report, 'comments_deleted'),
                    'collections' => Json::int($report, 'collections_deleted'),
                    'bookmarks' => Json::int($report, 'bookmarks_deleted'),
                    'appeals' => Json::int($report, 'appeals_closed'),
                    'api_keys' => Json::int($report, 'api_keys_revoked'),
                ]);
                $finished = $this->eraseServices($actor, $user, $deleted);
                if ($finished !== null) {
                    return $finished;
                }
                $this->removeUser($request, $user);

                return new ErasureResult($deleted, null, false);
            }
            if (Json::int($report, 'pastes_deleted', 0, self::BATCH) === 0) {
                return new ErasureResult($deleted, null, true);
            }
        }

        return new ErasureResult($deleted, 1, false);
    }

    private function eraseServices(Actor $actor, User $user, int $deleted): ?ErasureResult
    {
        try {
            $this->pay->erase($actor, $user->id);
            $this->telegram->erase($actor, $user->id);
        } catch (ServiceRefusal $refusal) {
            Log::warning('account erase paused', ['event' => 'account_erase', 'outcome' => 'payment_pending', 'code' => $refusal->error]);

            return new ErasureResult($deleted, PayUnavailable::DEFAULT_RETRY_AFTER, false, true);
        } catch (PayUnavailable|TgUnavailable $unavailable) {
            Log::warning('account erase paused', ['event' => 'account_erase', 'outcome' => 'service_unavailable', 'code' => $unavailable::service()]);

            return new ErasureResult($deleted, max(1, $unavailable->retryAfter), false);
        }

        return null;
    }

    private function removeUser(Request $request, User $user): void
    {
        DB::transaction(static function () use ($user): void {
            UsernamePolicy::lock($user->username);
            DB::insert('INSERT INTO retired_usernames (username) VALUES (?) ON CONFLICT (username) DO NOTHING', [$user->username]);
            DB::delete('DELETE FROM users WHERE id = ?', [$user->id]);
            DB::delete('DELETE FROM object_keys WHERE domain = ? AND ref = ?', [Domain::User->value, $user->id]);
        });
        $this->authenticator->logout($request);
    }
}
