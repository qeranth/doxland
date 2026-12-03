@use('App\Auth\TwoFactorState')
<span @class(['tfa', 'notice-ok' => $state === TwoFactorState::On, 'meta' => $state === TwoFactorState::Pending])>[{{ $state === TwoFactorState::On ? 'x' : ' ' }}] {{ __('account.two_factor.state.'.$state->value) }}</span>
