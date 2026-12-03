<?php

declare(strict_types=1);

namespace App\Support;

use App\Auth\Text;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Support\Http\JsonErrors;
use Illuminate\Http\JsonResponse;
use Illuminate\Support\Facades\Lang;

final class Refusals
{
    public const PASSED = [403, 404, 409, 410, 413, 422, 429];

    public static function message(CoreResponse $response): string
    {
        if ($response->status === 429) {
            return Text::get('public.errors.rate_limited', ['seconds' => self::retryAfter($response)]);
        }
        foreach ($response->fieldErrors() as $codes) {
            $message = Text::forCode('validation.codes.', $codes[0], 'validation.codes.not_allowed');

            return str_contains($message, ':field') ? Text::get('validation.codes.not_allowed') : $message;
        }
        $code = $response->errorCode();
        $reason = $response->errorReason();
        if ($code === 'not_eligible' && $reason !== null) {
            return Text::forCode('community.contest.cannot_vote.', $reason, 'common.errors.codes.not_allowed');
        }
        if ($code === 'forbidden' && $reason !== null && Lang::has('common.errors.codes.'.$reason)) {
            return Text::get('common.errors.codes.'.$reason);
        }
        if (Lang::has('common.errors.codes.'.$code)) {
            return Text::get('common.errors.codes.'.$code);
        }
        $message = Text::forCode('validation.codes.', $code, 'validation.codes.not_allowed');

        return str_contains($message, ':field') ? Text::get('validation.codes.not_allowed') : $message;
    }

    public static function refusable(CoreResponse $response): bool
    {
        return in_array($response->status, self::PASSED, true);
    }

    public static function json(CoreResponse $response): JsonResponse
    {
        if (! self::refusable($response)) {
            throw CoreFailure::from($response);
        }

        return JsonErrors::of($response);
    }

    public static function retryAfter(CoreResponse $response): int
    {
        return max(1, min(3600, $response->retryAfter() ?? 60));
    }
}
