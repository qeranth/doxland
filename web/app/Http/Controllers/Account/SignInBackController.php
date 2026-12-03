<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\ReturnPath;
use App\Http\Controllers\Controller;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;

final class SignInBackController extends Controller
{
    public function __invoke(Request $request, string $path): RedirectResponse
    {
        $target = '/'.$path;
        if (! ReturnPath::onSite($target)) {
            abort(404);
        }
        if ($request->user() !== null) {
            return redirect()->to($target, 303);
        }
        ReturnPath::remember($request, $target);

        return redirect()->route('login', [], 303);
    }
}
