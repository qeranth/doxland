<div class="passkey-panel" data-passkey-panel hidden>
@isset($or)
<p class="or-rule">{{ $or }}</p>
@endisset
<script type="application/json" id="doxland-passkey-options">{{ $options }}</script>
<form method="post" action="{{ $action }}" class="pform" data-passkey="{{ $purpose }}" data-nav="reload">
@csrf
<input type="hidden" name="passkey_response" value="">
<div class="acts"><x-button type="button" data-passkey-start>{{ $label }}</x-button><span class="status" data-passkey-status aria-live="polite"></span></div>
@isset($hint)
<p class="hint">{{ $hint }}</p>
@endisset
</form>
</div>
