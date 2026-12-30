# A chat the app cannot read

Each pair contains a request and its refusal. The chat’s plan does not grant read access. Cases 02 and 03 keep the original details and single-message errors. The watch and list read in 04 and 05 keep their outer code and add `detail.causes` for translation. The app must not retry a permission refusal as a connection failure.
