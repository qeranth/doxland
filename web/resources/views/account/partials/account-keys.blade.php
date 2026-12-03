<div class="after acts"><x-button primary data-account-submit hidden>{{ $submit }}</x-button><span class="status" data-account-status role="status" aria-live="polite"></span>@isset($cancel)<a href="{{ $cancel }}">[&nbsp;{{ __('account.reauth.cancel') }}&nbsp;]</a>@endisset</div>
<noscript><div class="after"><p class="notice notice-info">[*] {{ __('account.auth.nojs') }}</p></div></noscript>
