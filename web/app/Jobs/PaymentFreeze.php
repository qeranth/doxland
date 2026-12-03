<?php

declare(strict_types=1);

namespace App\Jobs;

use App\Core\Actor;
use App\Core\CoreFailure;
use App\Models\User;
use App\Pay\PayClient;
use App\Support\Internal\ServiceRefusal;
use Illuminate\Bus\Queueable;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Foundation\Bus\Dispatchable;
use Illuminate\Queue\InteractsWithQueue;
use Illuminate\Support\Facades\Log;
use InvalidArgumentException;

abstract class PaymentFreeze implements ShouldQueue
{
    use Dispatchable;
    use InteractsWithQueue;
    use Queueable;

    public const BACKOFF = [5, 10, 20, 40, 80, 160, 320, 600];

    public int $tries = 50;

    public int $timeout = 30;

    final public function __construct(
        public readonly string $userId,
        public readonly string $adminId,
        public readonly string $adminUsername,
        public readonly string $reason,
    ) {
        if (preg_match('/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/', $userId) !== 1 || mb_strlen($reason) < 1 || mb_strlen($reason) > 500) {
            throw new InvalidArgumentException('Invalid payment freeze job.');
        }
    }

    abstract protected function frozen(): bool;

    /** @return list<int> */
    public function backoff(): array
    {
        return self::BACKOFF;
    }

    public function handle(PayClient $pay): void
    {
        $user = User::query()->find($this->userId);
        if (! $user instanceof User || $user->isBanned() !== $this->frozen()) {
            return;
        }
        $actor = Actor::user($this->adminId, 'admin', $this->adminUsername, '127.0.0.1');
        try {
            $pay->freeze($actor, $this->userId, $this->reason, $this->frozen());
        } catch (ServiceRefusal|CoreFailure $refusal) {
            Log::error('payment freeze refused', ['kind' => 'payment_freeze', 'outcome' => $this->frozen() ? 'freeze' : 'unfreeze', 'code' => $refusal instanceof ServiceRefusal ? $refusal->error : 'not_found']);
            $this->fail($refusal);
        }
    }
}
