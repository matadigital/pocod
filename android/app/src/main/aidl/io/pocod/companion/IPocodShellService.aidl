package io.pocod.companion;

interface IPocodShellService {
    void destroy() = 16777114;
    String exec(in String command) = 1;
}
