// Thin C ABI over JSBSim's FGFDMExec so Rust can drive it without C++ name
// mangling. Every entry point catches C++ exceptions: unwinding across the
// FFI boundary is undefined behaviour.

#include <exception>
#include <string>

#include "FGFDMExec.h"
#include "initialization/FGInitialCondition.h"
#include "simgear/misc/sg_path.hxx"

using JSBSim::FGFDMExec;

namespace {
thread_local std::string g_last_error;

void set_error(const char* what) { g_last_error = what ? what : "unknown error"; }
}  // namespace

extern "C" {

const char* zvjsb_last_error() { return g_last_error.c_str(); }

FGFDMExec* zvjsb_new(const char* root_dir) {
  try {
    auto* fdm = new FGFDMExec();
    fdm->SetDebugLevel(0);
    fdm->SetRootDir(SGPath::fromUtf8(root_dir));
    fdm->SetAircraftPath(SGPath("aircraft"));
    fdm->SetEnginePath(SGPath("engine"));
    fdm->SetSystemsPath(SGPath("systems"));
    return fdm;
  } catch (const std::exception& e) {
    set_error(e.what());
  } catch (...) {
    set_error("unknown exception in zvjsb_new");
  }
  return nullptr;
}

void zvjsb_free(FGFDMExec* fdm) { delete fdm; }

int zvjsb_load_model(FGFDMExec* fdm, const char* model) {
  try {
    if (fdm->LoadModel(std::string(model))) return 0;
    set_error("LoadModel returned false");
  } catch (const std::exception& e) {
    set_error(e.what());
  } catch (...) {
    set_error("unknown exception in LoadModel");
  }
  return -1;
}

void zvjsb_set_dt(FGFDMExec* fdm, double dt) { fdm->Setdt(dt); }

int zvjsb_run_ic(FGFDMExec* fdm) {
  try {
    if (fdm->RunIC()) return 0;
    set_error("RunIC returned false");
  } catch (const std::exception& e) {
    set_error(e.what());
  } catch (...) {
    set_error("unknown exception in RunIC");
  }
  return -1;
}

int zvjsb_run(FGFDMExec* fdm) {
  try {
    if (fdm->Run()) return 0;
    set_error("Run returned false");
  } catch (const std::exception& e) {
    set_error(e.what());
  } catch (...) {
    set_error("unknown exception in Run");
  }
  return -1;
}

int zvjsb_trim(FGFDMExec* fdm, int mode) {
  try {
    fdm->DoTrim(mode);
    return 0;
  } catch (const std::exception& e) {
    set_error(e.what());
  } catch (...) {
    set_error("trim failed");
  }
  return -1;
}

double zvjsb_get(FGFDMExec* fdm, const char* name) {
  try {
    return fdm->GetPropertyValue(std::string(name));
  } catch (...) {
    return 0.0;
  }
}

void zvjsb_set(FGFDMExec* fdm, const char* name, double value) {
  try {
    fdm->SetPropertyValue(std::string(name), value);
  } catch (...) {
  }
}

int zvjsb_has_property(FGFDMExec* fdm, const char* name) {
  try {
    return fdm->GetPropertyManager()->HasNode(std::string(name)) ? 1 : 0;
  } catch (...) {
    return 0;
  }
}

double zvjsb_sim_time(FGFDMExec* fdm) { return fdm->GetSimTime(); }

}  // extern "C"
