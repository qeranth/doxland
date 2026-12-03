@php
    $codeField = is_string($prefix ?? null) && preg_match('/\A[a-z][a-z0-9-]{0,31}\z/', $prefix) === 1 ? $prefix.'-code' : 'code';
    $codeErrors = ($codeErrorsHere ?? true) === true ? $errors->get('code') : [];
@endphp
<label for="{{ $codeField }}">{{ __('account.two_factor.code') }}</label>
<div class="ctl">
<input type="text" id="{{ $codeField }}" name="code" required maxlength="32" inputmode="numeric" autocomplete="one-time-code" autocapitalize="off" spellcheck="false" dir="ltr" class="code-input" aria-describedby="{{ $codeField }}-hint @if ($codeErrors !== []) {{ $codeField }}-error @endif" @if ($codeErrors !== []) aria-invalid="true" @endif>
<x-field-error id="{{ $codeField }}-error" :messages="$codeErrors" />
<span class="hint" id="{{ $codeField }}-hint">{{ __('admin.common.code_hint') }}</span>
</div>
