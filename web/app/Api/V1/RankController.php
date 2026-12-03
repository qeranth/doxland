<?php

declare(strict_types=1);

namespace App\Api\V1;

use App\Api\ApiError;
use App\Api\Respond;
use App\Auth\CurrentUser;
use App\Auth\Throttle;
use App\Auth\ThrottleRule;
use App\Core\Actor;
use App\Core\Ranks;
use App\Http\Controllers\Public\RanksController;
use App\Pay\PayClient;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final readonly class RankController
{
    public const REF = '/\A'.RanksController::REF.'\z/';

    public function __construct(
        private PayClient $pay,
        private Throttle $throttle,
    ) {}

    public function show(Request $request): JsonResponse|Response
    {
        $account = $this->pay->account(Actor::fromRequest($request));

        return Respond::cached($request, ['rank' => [
            'rank' => $account->displayRank(),
            'credit_cents' => $account->creditCents,
            'open_orders' => $account->openOrders,
            'frozen' => $account->frozen,
        ]], Respond::PRIVATE_REVALIDATE);
    }

    public function order(Request $request, string $ref): JsonResponse|Response
    {
        if (preg_match(self::REF, $ref) !== 1) {
            throw ApiError::notFound();
        }
        $user = CurrentUser::of($request);
        $blocked = $this->throttle->attempt(ThrottleRule::OrderStatus, $user->id);
        if ($blocked > 0) {
            throw ApiError::rateLimited($blocked);
        }
        $order = $this->pay->findOrder(Actor::fromRequest($request), $ref);
        if ($order->state === 'fulfilled') {
            Ranks::forget($request->session());
        }

        return Respond::cached($request, ['order' => ['ref' => $order->ref] + RanksController::statusOf($order)], Respond::PRIVATE_REVALIDATE);
    }
}
