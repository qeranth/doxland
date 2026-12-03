<?php

declare(strict_types=1);

namespace App\Support\Http;

use App\Http\Middleware\StartSession;
use Closure;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\View;
use Illuminate\Support\MessageBag;
use Illuminate\Support\ViewErrorBag;
use Symfony\Component\HttpFoundation\Response;

final class FormBack
{
    /**
     * @param  array<string, string>  $errors
     * @param  array<string, mixed>  $with
     * @param  Closure(): Response  $render
     */
    public static function to(Request $request, string $url, array $errors, array $with, Closure $render, int $status = 422): Response|RedirectResponse
    {
        if (! StartSession::isEphemeral($request)) {
            return redirect()->to($url, 303)->withErrors($errors)->with($with);
        }
        $session = $request->session();
        foreach ($with as $key => $value) {
            $session->now($key, $value);
        }
        $bag = (new ViewErrorBag)->put('default', new MessageBag($errors));
        $session->now('errors', $bag);
        View::share('errors', $bag);
        $response = $render();
        $response->setStatusCode($status);

        return $response;
    }
}
