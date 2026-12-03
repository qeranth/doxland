@if (($stepupOptions ?? null) !== null)
<div class="after" data-stepup-panel hidden>
<input type="hidden" name="stepup_response" value="">
<span class="acts"><x-button type="button" data-stepup-start hidden>{{ __('account.stepup.use_passkey') }}</x-button><span class="status" data-stepup-status aria-live="polite"></span></span>
</div>
@endif
