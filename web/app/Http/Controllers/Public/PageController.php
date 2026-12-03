<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Http\Controllers\Controller;
use Illuminate\Http\Response;

final class PageController extends Controller
{
    public function api(): Response
    {
        return response()->view('docs.api', ['base' => self::base()]);
    }

    public function cli(): Response
    {
        return response()->view('docs.cli', ['base' => self::base()]);
    }

    public function tos(): Response
    {
        return response()->view('pages.tos');
    }

    public function privacy(): Response
    {
        return response()->view('pages.privacy');
    }

    public function rules(): Response
    {
        return response()->view('pages.rules');
    }

    private static function base(): string
    {
        return rtrim(config()->string('app.url'), '/');
    }

    public function contact(): Response
    {
        $email = config('doxland.contact_email');

        return response()->view('pages.contact', [
            'email' => is_string($email) && filter_var($email, FILTER_VALIDATE_EMAIL) !== false ? $email : null,
        ]);
    }
}
